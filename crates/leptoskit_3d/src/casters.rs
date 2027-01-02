//! What casts shadows: every caster of a frame, listed once for each shadow
//! map that needs it.
//!
//! The camera's draws say nothing about shadows. A post behind the viewer is
//! never drawn, yet at sunrise its shadow crosses the whole picture. So casters
//! are gathered apart from the draws, and each is tested against the maps
//! instead of the views.

use std::cmp::Ordering;
use std::ops::Range;
use std::sync::Arc;

use glam::Mat4;
use glam::Vec3;
use glam::Vec4;
use xxhash_rust::xxh3::xxh3_128;

use crate::asset::Aabb;
use crate::asset::Primitive;
use crate::asset::SkinVertex;
use crate::asset::Vertex;
use crate::compute_skin::DeformedFrame;
use crate::gpu::Gpu;
use crate::lighting::MAX_LOCAL_SHADOWS;
use crate::morph_sums::MorphSource;
use crate::renderer::NONE;
use crate::upload::GpuAsset;
use crate::upload::Growable;

/// The most sun cascades a frame draws.
pub(crate) const MAX_CASCADES: usize = 4;
/// The most shadow maps a frame draws: the sun's cascades, then the spot
/// lights' tiles.
pub(crate) const MAX_SHADOW_MAPS: usize = MAX_CASCADES + MAX_LOCAL_SHADOWS;

/// The most planes around a [`CasterVolume`]: a slice of a view has six sides
/// and twelve edges, and the sun sees at most six of the edges as its outline.
/// One more leaves out what is too near.
const MAX_PLANES: usize = 13;

/// What a shadow map can be shaded by: the planes around it, each
/// `ax + by + cz + d >= 0` inside.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CasterVolume {
	planes: [Vec4; MAX_PLANES],
	count: usize,
}

impl CasterVolume {
	fn new(planes: impl IntoIterator<Item = Vec4>) -> Self {
		let mut volume = Self {
			planes: [Vec4::ZERO; MAX_PLANES],
			count: 0,
		};

		for plane in planes {
			volume.planes[volume.count] = plane;
			volume.count += 1;
		}

		volume
	}

	/// The volume of a spot light's cone, from its light out to its range.
	pub fn spot(view_projection: &Mat4) -> Self {
		let [x, y, z, w] = [0, 1, 2, 3].map(|row| view_projection.row(row));
		Self::new([w + x, w - x, w + y, w - y, z, w - z])
	}

	/// The volume of what one view sees of a cascade: all that can shade the
	/// slice of the view with these corners, and no more. It is the slice,
	/// drawn out without end toward the sun, because at 5° a palm 170 m away still
	/// shades the ground.
	///
	/// The corners are bottom left, bottom right, top left, top right, at the
	/// near end and then at the far one. The volume is `margin` metres wider all
	/// round, for a filter that reads beyond the point it is asked about.
	pub fn sun_on_slice(corners: &[Vec3; 8], toward_sun: Vec3, margin: f32) -> Self {
		/// Each side by its corners, and each edge by its ends and the two sides
		/// that meet there.
		const SIDES: [[usize; 3]; 6] = [
			[0, 1, 2],
			[4, 5, 6],
			[0, 2, 4],
			[1, 3, 5],
			[0, 1, 4],
			[2, 3, 6],
		];
		const EDGES: [[usize; 4]; 12] = [
			[0, 1, 0, 4],
			[2, 3, 0, 5],
			[0, 2, 0, 2],
			[1, 3, 0, 3],
			[4, 5, 1, 4],
			[6, 7, 1, 5],
			[4, 6, 1, 2],
			[5, 7, 1, 3],
			[0, 4, 2, 4],
			[2, 6, 2, 5],
			[1, 5, 3, 4],
			[3, 7, 3, 5],
		];
		let middle = corners.iter().sum::<Vec3>() / 8.0;
		// A plane through `point`, turned so that the slice is inside.
		let facing_in = |normal: Vec3, point: Vec3| {
			let normal = normal.normalize_or_zero();
			let normal = if normal.dot(middle - point) < 0.0 {
				-normal
			} else {
				normal
			};

			normal.extend(margin - normal.dot(point))
		};
		let sides = SIDES.map(|[a, b, c]| {
			let [a, b, c] = [corners[a], corners[b], corners[c]];
			facing_in((b - a).cross(c - a), a)
		});
		// A side that the sun is behind stays. One that faces the sun is drawn
		// out of the way, and the edges around those become sides.
		let stays = sides.map(|side| side.truncate().dot(toward_sun) >= 0.0);
		let outline = EDGES
			.iter()
			.filter(|[_, _, a, b]| stays[*a] != stays[*b])
			.map(|[a, b, ..]| {
				let (a, b) = (corners[*a], corners[*b]);
				facing_in((b - a).cross(toward_sun), a)
			});
		let kept = sides
			.iter()
			.zip(stays)
			.filter_map(|(side, stays)| stays.then_some(*side));
		Self::new(kept.chain(outline))
	}

	/// The same volume without what lies less than `distance` metres along
	/// `direction` from the world's origin.
	pub fn beyond(mut self, direction: Vec3, distance: f32) -> Self {
		self.planes[self.count] = direction.extend(-distance);
		self.count += 1;
		self
	}

	/// Whether any of `bounds` may be inside.
	fn holds(&self, bounds: &Aabb) -> bool {
		self.planes[..self.count].iter().all(|plane| {
			let normal = plane.truncate();
			let corner = Vec3::select(normal.cmpge(Vec3::ZERO), bounds.max, bounds.min);
			normal.dot(corner) + plane.w >= 0.0
		})
	}
}

/// Where a box is to the planes around a view or a shadow map.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Within {
	Outside,
	Partly,
	Wholly,
}

impl Within {
	/// Where everything inside `bounds` is. A box inside `bounds` agrees with this
	/// to the last bit, because its corners are no farther along any plane.
	pub fn new(planes: &[Vec4], bounds: &Aabb) -> Self {
		let mut wholly = true;

		for plane in planes {
			let normal = plane.truncate();
			let ahead = normal.cmpge(Vec3::ZERO);
			let nearest = Vec3::select(ahead, bounds.max, bounds.min);
			let farthest = Vec3::select(ahead, bounds.min, bounds.max);
			let reaches = normal.dot(nearest) + plane.w >= 0.0;

			if !reaches {
				return Self::Outside;
			}

			wholly &= normal.dot(farthest) + plane.w >= 0.0;
		}

		if wholly { Self::Wholly } else { Self::Partly }
	}
}

/// The shadow maps of a frame, by what can cast into each.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct CasterVolumes {
	/// How many maps there are.
	maps: usize,
	/// World-space texel size for each sun cascade (used to skip sub-texel specks
	/// in coarse outer cascades without affecting geometric `holding` queries).
	cascade_count: usize,
	cascade_texels: [f32; MAX_CASCADES],
	/// The volumes, each with the map it is for. A map can have several.
	volumes: Vec<(usize, CasterVolume)>,
}

impl CasterVolumes {
	pub fn clear(&mut self) {
		self.maps = 0;
		self.cascade_count = 0;
		self.cascade_texels = [0.0; MAX_CASCADES];
		self.volumes.clear();
	}

	/// Records the sun cascades' world-space texel sizes for sub-texel culling.
	pub fn set_cascade_texels(&mut self, count: usize, texels: [f32; MAX_CASCADES]) {
		self.cascade_count = count.min(MAX_CASCADES);
		self.cascade_texels = texels;
	}

	/// One bit per map where `bounds` spans at least one shadow texel in its
	/// largest dimension (spot maps are always kept). Sub-texel specks in coarse
	/// outer cascades cannot reliably cover a texel center and only add aliasing.
	pub fn large_enough(&self, bounds: &Aabb) -> u32 {
		if bounds.is_empty() {
			return 0;
		}

		let extent = (bounds.max - bounds.min).max_element();
		let mut keep = self.all();

		for (index, &texel) in self.cascade_texels[..self.cascade_count].iter().enumerate() {
			if texel > 0.0 && extent < texel {
				keep &= !(1 << index);
			}
		}

		keep
	}

	/// Adds the next map, for nothing yet.
	pub fn add_map(&mut self) {
		debug_assert!(self.maps < MAX_SHADOW_MAPS);
		self.maps += 1;
	}

	/// Adds the next map, for what is in `volume`.
	pub fn push(&mut self, volume: CasterVolume) {
		self.add_map();
		self.widen(volume);
	}

	/// Lets what is in `volume` cast into the last map too.
	pub fn widen(&mut self, volume: CasterVolume) {
		debug_assert!(self.maps > 0);
		self.volumes.push((self.maps - 1, volume));
	}

	pub fn is_empty(&self) -> bool {
		self.maps == 0
	}

	/// Becomes what `other` is, in the room it has.
	pub fn copy_from(&mut self, other: &Self) {
		self.maps = other.maps;
		self.cascade_count = other.cascade_count;
		self.cascade_texels = other.cascade_texels;
		self.volumes.clone_from(&other.volumes);
	}

	/// The maps something at `bounds` may cast into, one bit each.
	pub fn holding(&self, bounds: &Aabb) -> u32 {
		self.holding_of(self.all(), bounds)
	}

	/// Those of `maps` that something at `bounds` may cast into.
	pub fn holding_of(&self, maps: u32, bounds: &Aabb) -> u32 {
		if maps == 0 {
			return 0;
		}

		self.volumes
			.iter()
			.filter(|(map, volume)| maps & (1 << map) != 0 && volume.holds(bounds))
			.fold(0, |maps, (map, _)| maps | 1 << map)
	}

	/// The maps that everything inside `bounds` may cast into, and those that
	/// some of it may.
	pub fn around(&self, bounds: &Aabb) -> (u32, u32) {
		let (mut wholly, mut partly) = (0, 0);

		for (map, volume) in &self.volumes {
			match Within::new(&volume.planes[..volume.count], bounds) {
				Within::Wholly => wholly |= 1 << map,
				Within::Partly => partly |= 1 << map,
				Within::Outside => {}
			}
		}

		// One volume that holds it whole is enough.
		(wholly, partly & !wholly)
	}

	/// Every map, for casters whose bounds are not known.
	pub fn all(&self) -> u32 {
		(1 << self.maps) - 1
	}
}

/// A caster's per-instance attributes: 64 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct CasterRecord {
	/// The first three rows of its matrix; the last is always `0 0 0 1`.
	model: [[f32; 4]; 3],
	/// Where its joints and morph weights start in the frame's data texture,
	/// and two unused words.
	params: [u32; 4],
}

impl CasterRecord {
	pub fn new(model: &Mat4, [joints, morph]: [u32; 2]) -> Self {
		Self {
			model: [0, 1, 2].map(|row| model.row(row).to_array()),
			params: [joints, morph, 0, 0],
		}
	}

	/// Builds a caster record directly from a column-major 4x4 matrix without constructing a `Mat4`.
	#[inline]
	pub const fn from_col_matrix(m: [[f32; 4]; 4], [joints, morph]: [u32; 2]) -> Self {
		Self {
			model: [
				[m[0][0], m[1][0], m[2][0], m[3][0]],
				[m[0][1], m[1][1], m[2][1], m[3][1]],
				[m[0][2], m[1][2], m[2][2], m[3][2]],
			],
			params: [joints, morph, 0, 0],
		}
	}

	/// The `[joints, morph]` texel offsets carried by this caster instance.
	pub const fn texels(&self) -> [u32; 2] {
		[self.params[0], self.params[1]]
	}

	/// The same, with what it says of the frame's data as `counted` gives it.
	#[cfg(all(test, not(target_arch = "wasm32")))]
	pub fn recounted(mut self, counted: impl Fn(u32) -> u32) -> Self {
		let [joints, morph, ..] = &mut self.params;
		*joints = counted(*joints);
		*morph = counted(*morph);
		self
	}
}

/// One primitive that casts, and the maps it casts into.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Caster {
	/// One bit for each map.
	pub maps: u32,
	pub asset: usize,
	/// The material whose alpha cuts it out, or `None` where it is solid.
	pub cutout: Option<usize>,
	/// Face culling mode index for solid casters (`0`: none, `1`: back, `2`: front).
	/// Closed single-sided solid meshes cull their back faces to halve raster work.
	pub hidden: u8,
	/// Whether its shadow is as thin as its alpha says, which a pattern does that
	/// differs between frames.
	pub by_alpha: bool,
	pub first_index: u32,
	pub index_count: u32,
	pub vertex_count: u32,
	pub vertex_offset: u64,
	pub skin_offset: Option<u64>,
	pub morphs: MorphSource,
	/// Whether it can share an instanced draw with the same primitive
	/// elsewhere.
	pub batchable: bool,
	pub record: CasterRecord,
}

impl Caster {
	/// `primitive`, of the frame's asset number `asset`, where `record` puts it.
	pub fn new(
		maps: u32,
		asset: usize,
		primitive: &Primitive,
		skinned: bool,
		cutout: Option<usize>,
		record: CasterRecord,
	) -> Self {
		Self {
			maps,
			asset,
			cutout,
			hidden: 0,
			by_alpha: false,
			first_index: primitive.first_index,
			index_count: primitive.index_count,
			vertex_count: primitive.vertex_count,
			vertex_offset: u64::from(primitive.base_vertex) * size_of::<Vertex>() as u64,
			skin_offset: primitive
				.skin_base
				.filter(|_| skinned)
				.map(|base| u64::from(base) * size_of::<SkinVertex>() as u64),
			morphs: MorphSource::None,
			batchable: true,
			record,
		}
	}

	/// Whether one instanced draw can hold both.
	fn shares_draw(&self, other: &Self) -> bool {
		self.batchable && other.batchable && self.order(other).is_eq()
	}

	/// Groups casters by what has to be bound to draw them, solid ones first.
	pub fn order(&self, other: &Self) -> Ordering {
		let key = |caster: &Self| {
			(
				caster.cutout.is_some(),
				caster.hidden,
				caster.skin_offset.is_some(),
				caster.asset,
				caster.cutout,
				caster.vertex_offset,
				caster.skin_offset,
				caster.morphs,
				caster.first_index,
			)
		};
		key(self).cmp(&key(other))
	}
}

/// What a shadow map shows, in so few bits that two frames can be compared. Two maps
/// that look from the same place and have equal marks come out alike.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Mark {
	/// The sum of every caster's own. So their order doesn't count, as it doesn't in a
	/// map, which keeps what is nearest.
	casters: u128,
	/// Whether the frame's data says where some of them are, and not their records
	/// alone.
	posed: bool,
	/// The same for the morph targets that the frame has added up.
	summed: bool,
	/// Whether some of them have a shadow that is thinned out by a pattern.
	by_alpha: bool,
}

impl Mark {
	/// What one `caster` adds, of the asset with this `id`.
	pub fn of(caster: &Caster, id: u64) -> Self {
		let [_, morph, ..] = caster.record.params;
		let what = [
			caster.cutout.map_or(u64::MAX, |material| material as u64),
			caster.skin_offset.unwrap_or(u64::MAX),
			caster.vertex_offset,
			u64::from(caster.first_index) << 32 | u64::from(caster.index_count),
			id,
			(caster.morphs as u64) | (u64::from(caster.hidden) << 8),
		];
		let mut bytes = [0; size_of::<CasterRecord>() + size_of::<[u64; 6]>()];
		let (record, rest) = bytes.split_at_mut(size_of::<CasterRecord>());
		record.copy_from_slice(bytemuck::bytes_of(&caster.record));
		rest.copy_from_slice(bytemuck::bytes_of(&what));

		Self {
			casters: xxh3_128(&bytes),
			posed: caster.skin_offset.is_some() || morph != NONE,
			summed: caster.morphs == MorphSource::Sums,
			by_alpha: caster.by_alpha,
		}
	}

	/// The mark of a map with the casters of both.
	pub fn and(self, other: Self) -> Self {
		Self {
			casters: self.casters.wrapping_add(other.casters),
			posed: self.posed || other.posed,
			summed: self.summed || other.summed,
			by_alpha: self.by_alpha || other.by_alpha,
		}
	}

	/// Whether its map differs between frames in which nothing moves.
	pub fn is_by_alpha(self) -> bool {
		self.by_alpha
	}

	/// The same with the poses that some of its casters have in this frame, if any do.
	/// `data` and `sums` are only worked out where they count.
	pub fn in_pose(mut self, data: impl FnOnce() -> u128, sums: impl FnOnce() -> u128) -> Self {
		let poses = [self.posed.then(data), self.summed.then(sums)];

		for pose in poses.into_iter().flatten() {
			let both = [self.casters, pose];
			self.casters = xxh3_128(bytemuck::bytes_of(&both));
		}

		self
	}
}

/// Some instances of one primitive, in one map.
#[derive(Clone, Debug)]
pub(crate) struct CasterDraw {
	/// The caster they are instances of.
	pub caster: usize,
	pub instances: Range<u32>,
}

/// The pipelines that draw casters into a depth map.
#[derive(Clone, Debug)]
pub(crate) struct CasterPipelines {
	/// Without a fragment stage: `[hidden_side][static_packed_12b, skinned_packed_12b, deformed_48b]`.
	pub solid: [[wgpu::RenderPipeline; 3]; 3],
	/// With one that drops what the material cuts out: static, then skinned.
	pub cutout: [wgpu::RenderPipeline; 2],
}

/// The casters of a frame, and the draws that put them in each map. Kept
/// between frames, so a steady scene allocates nothing.
pub(crate) struct CasterList {
	casters: Vec<Caster>,
	records: Vec<CasterRecord>,
	draws: Vec<CasterDraw>,
	/// Which of `draws` belong to each map.
	maps: Vec<Range<usize>>,
	/// What each map shows of them.
	marks: Vec<Mark>,
	pub instances: Growable,
}

impl Default for CasterList {
	fn default() -> Self {
		Self {
			casters: Vec::new(),
			records: Vec::new(),
			draws: Vec::new(),
			maps: Vec::new(),
			marks: Vec::new(),
			instances: Growable::new("leptoskit_3d casters", wgpu::BufferUsages::VERTEX),
		}
	}
}

impl CasterList {
	pub fn clear(&mut self) {
		self.casters.clear();
		self.records.clear();
		self.draws.clear();
		self.maps.clear();
		self.marks.clear();
	}

	pub fn push(&mut self, caster: Caster) {
		self.casters.push(caster);
	}

	/// Lists the casters of each of `maps` shadow maps, and sends their
	/// instances to the GPU. The casters count in `assets`.
	pub fn finish(&mut self, maps: usize, assets: &[Arc<GpuAsset>], gpu: &Gpu) {
		self.batch(maps);
		self.mark(maps, |asset| assets[asset].id);
		self.instances.upload(
			gpu.device(),
			gpu.queue(),
			bytemuck::cast_slice(&self.records),
		);
	}

	fn batch(&mut self, maps: usize) {
		// Casters that are equal here are copies of one primitive, so which comes
		// first shows nowhere. A stable sort would allocate in every frame.
		self.casters.sort_unstable_by(Caster::order);

		for map in 0..maps {
			let start = self.draws.len();
			self.batch_map(1 << map, start);
			self.maps.push(start..self.draws.len());
		}
	}

	/// Marks each of `maps` shadow maps with what casts into it, where `id` tells
	/// assets apart.
	fn mark(&mut self, maps: usize, id: impl Fn(usize) -> u64) {
		self.marks.clear();
		self.marks.resize(maps, Mark::default());

		for caster in self.casters.iter().filter(|caster| caster.maps != 0) {
			let mark = Mark::of(caster, id(caster.asset));

			for (map, marks) in self.marks.iter_mut().enumerate() {
				if caster.maps & (1 << map) != 0 {
					*marks = marks.and(mark);
				}
			}
		}
	}

	/// What `map` shows of these casters.
	pub fn mark_of(&self, map: usize) -> Mark {
		self.marks.get(map).copied().unwrap_or_default()
	}

	/// Starts the marks of `maps` shadow maps, for whoever lays them out.
	pub fn marks(&mut self, maps: usize) -> &mut [Mark] {
		self.marks.clear();
		self.marks.resize(maps, Mark::default());
		&mut self.marks
	}

	/// Adds the draws of the map with this bit, the first of them at `start`.
	/// Copies of a primitive lie side by side, so each joins the draw before it.
	fn batch_map(&mut self, map: u32, start: usize) {
		for (index, caster) in self.casters.iter().enumerate() {
			if caster.maps & map == 0 {
				continue;
			}

			let instance = self.records.len() as u32;
			self.records.push(caster.record);

			let joined = self.draws[start..]
				.last_mut()
				.filter(|last| self.casters[last.caster].shares_draw(caster));

			if let Some(last) = joined {
				last.instances.end += 1;
				continue;
			}

			self.draws.push(CasterDraw {
				caster: index,
				instances: instance..instance + 1,
			});
		}
	}

	/// Has this be a list of `kinds`, each of which stands for all the casters
	/// that one draw can draw, in the order they are drawn.
	pub fn set_kinds(&mut self, kinds: Vec<Caster>) {
		self.casters = kinds;
	}

	pub fn kinds(&self) -> usize {
		self.casters.len()
	}

	/// Draws as many of each kind as `counts` says, for one of `maps` shadow maps
	/// after the other. Has each count be where the first of those instances
	/// goes, and returns how many there are together.
	pub fn lay_out(&mut self, maps: usize, counts: &mut [u32]) -> usize {
		let kinds = self.kinds();
		let mut end = 0;
		self.draws.clear();
		self.maps.clear();

		for map in 0..maps {
			end = self.lay_out_map(end, &mut counts[map * kinds..(map + 1) * kinds]);
		}

		end as usize
	}

	/// Lays out one more map, whose instances are `start` and the ones after it.
	/// Returns where those of the next map start.
	fn lay_out_map(&mut self, start: u32, counts: &mut [u32]) -> u32 {
		let first = self.draws.len();
		let mut end = start;

		for (caster, count) in counts.iter_mut().enumerate() {
			let instances = end..end + *count;
			end = instances.end;
			*count = instances.start;

			if !instances.is_empty() {
				self.draws.push(CasterDraw { caster, instances });
			}
		}

		self.maps.push(first..self.draws.len());
		end
	}

	/// How many draws the maps take together, and how many triangles.
	pub fn totals(&self) -> (u32, u64) {
		let triangles = self
			.draws
			.iter()
			.map(|draw| {
				u64::from(self.casters[draw.caster].index_count / 3) * draw.instances.len() as u64
			})
			.sum();
		(self.draws.len() as u32, triangles)
	}

	/// Every draw, with the map it is in and the caster it is instances of.
	#[cfg(all(test, not(target_arch = "wasm32")))]
	pub fn drawn(&self) -> impl Iterator<Item = (usize, &Caster, Range<usize>)> {
		self.maps.iter().enumerate().flat_map(move |(map, draws)| {
			self.draws[draws.clone()].iter().map(move |draw| {
				let Range { start, end } = draw.instances;
				(
					map,
					&self.casters[draw.caster],
					start as usize..end as usize,
				)
			})
		})
	}

	pub fn records(&self) -> &[CasterRecord] {
		&self.records
	}

	/// All batched draws across every shadow map.
	pub fn all_draws(&self) -> &[CasterDraw] {
		&self.draws
	}

	/// All casters referenced by [`Self::all_draws`].
	pub fn casters(&self) -> &[Caster] {
		&self.casters
	}

	/// Draw index range for `map` inside [`Self::all_draws`].
	fn draw_range(&self, map: usize) -> Range<usize> {
		self.maps.get(map).cloned().unwrap_or(0..0)
	}

	/// The draws of one map.
	fn draws(&self, map: usize) -> &[CasterDraw] {
		self.maps
			.get(map)
			.map_or(&[], |draws| &self.draws[draws.clone()])
	}
}

/// A frame's casters, with what drawing them binds.
#[derive(Clone, Copy)]
pub(crate) struct FrameCasters<'a> {
	/// Those worked out in this frame, and those kept from the last ones.
	pub lists: [&'a CasterList; 2],
	/// The assets [`Caster::asset`] counts in.
	pub assets: &'a [Arc<GpuAsset>],
	/// The morph targets the frame has added up.
	pub morph_sums: &'a wgpu::BindGroup,
	/// Optional live GPU compute-skinned vertex buffer and draw ranges for `lists[0]`.
	pub deformed: Option<&'a DeformedFrame<'a>>,
	/// What each map shows of both lists.
	pub marks: &'a [Mark],
	/// Whether every map is drawn, also one that is as the last frame left it.
	pub anew: bool,
}

impl FrameCasters<'_> {
	/// Whether nothing casts into `map`. It must still be cleared.
	pub fn is_empty(&self, map: usize) -> bool {
		self.lists.iter().all(|list| list.draws(map).is_empty())
	}

	/// Whether `lists[list_index]` has any draws for `map`.
	pub fn has_list(&self, list_index: usize, map: usize) -> bool {
		!self.lists[list_index].draws(map).is_empty()
	}

	/// Draws what casts into `map`. Group 0 is the map's own and is bound
	/// already.
	pub fn draw(&self, map: usize, pass: &mut wgpu::RenderPass<'_>, pipelines: &CasterPipelines) {
		for list_index in 0..self.lists.len() {
			self.draw_only(list_index, map, pass, pipelines);
		}
	}

	/// Draws only `lists[list_index]` into `map`.
	pub fn draw_only(
		&self,
		list_index: usize,
		map: usize,
		pass: &mut wgpu::RenderPass<'_>,
		pipelines: &CasterPipelines,
	) {
		let deformed = (list_index == 0).then_some(self.deformed).flatten();
		self.draw_list(self.lists[list_index], map, pass, pipelines, deformed);
	}

	/// Draws what of `list` casts into `map`, and binds only what differs from
	/// one draw to the next.
	fn draw_list(
		&self,
		list: &CasterList,
		map: usize,
		pass: &mut wgpu::RenderPass<'_>,
		pipelines: &CasterPipelines,
		deformed: Option<&DeformedFrame<'_>>,
	) {
		let Some(instances) = &list.instances.buffer else {
			return;
		};
		let draw_range = list.draw_range(map);

		if draw_range.is_empty() {
			return;
		}

		let mut state = CasterBindState::default();

		for draw_idx in draw_range {
			let draw = &list.draws[draw_idx];
			let caster = &list.casters[draw.caster];
			let asset = &self.assets[caster.asset];
			let deformed_bases = deformed.and_then(|frame| frame.caster_bases(draw_idx));

			state.bind_common(
				pass,
				pipelines,
				asset,
				caster,
				self.morph_sums,
				deformed_bases.is_some(),
			);

			if let (Some(frame), Some(bases)) = (deformed, deformed_bases) {
				state.draw_deformed(pass, caster, frame, bases);
				continue;
			}

			state.draw_regular(pass, asset, caster, instances, draw.instances.clone());
		}
	}
}

/// Tracks redundant GPU state bindings across draws in one shadow map pass.
#[derive(Default)]
struct CasterBindState {
	pipe: Option<(bool, u8, u8)>,
	morphs: Option<(usize, MorphSource)>,
	asset: Option<usize>,
	cutout: Option<(usize, usize)>,
	vb0: Option<(usize, u64, bool)>,
	vb1_deformed: Option<bool>,
	skin: Option<(usize, u64)>,
}

impl CasterBindState {
	/// Binds pipeline, morph bind group, index buffer, and cutout material only
	/// when they differ from the previous caster draw in this shadow map pass.
	fn bind_common(
		&mut self,
		pass: &mut wgpu::RenderPass<'_>,
		pipelines: &CasterPipelines,
		asset: &GpuAsset,
		caster: &Caster,
		morph_sums: &wgpu::BindGroup,
		use_deformed: bool,
	) {
		let pipe_key = caster_pipeline_key(caster, use_deformed);

		if self.pipe != Some(pipe_key) {
			pass.set_pipeline(caster_pipeline_for(pipelines, pipe_key));
			self.pipe = Some(pipe_key);
		}

		if self.morphs != Some((caster.asset, caster.morphs)) {
			pass.set_bind_group(1, asset.morphs(caster.morphs, morph_sums), &[]);
			self.morphs = Some((caster.asset, caster.morphs));
		}

		if self.asset != Some(caster.asset) {
			pass.set_index_buffer(asset.indices.slice(..), wgpu::IndexFormat::Uint32);
			self.asset = Some(caster.asset);
		}

		if let Some(material) = caster.cutout
			&& self.cutout != Some((caster.asset, material))
		{
			pass.set_bind_group(2, &asset.materials[material].bind_group, &[]);
			self.cutout = Some((caster.asset, material));
		}
	}

	fn draw_deformed(
		&mut self,
		pass: &mut wgpu::RenderPass<'_>,
		caster: &Caster,
		frame: &DeformedFrame<'_>,
		bases: &[u32],
	) {
		if self.vb1_deformed != Some(true) {
			pass.set_vertex_buffer(1, frame.identity_caster_buf.slice(..));
			self.vb1_deformed = Some(true);
		}

		if self.vb0 != Some((usize::MAX, 0, true)) {
			pass.set_vertex_buffer(0, frame.cur_buf.slice(..));
			self.vb0 = Some((usize::MAX, 0, true));
		}

		let indices = caster.first_index..caster.first_index + caster.index_count;

		for &base_vertex in bases {
			pass.draw_indexed(indices.clone(), base_vertex as i32, 0..1);
		}
	}

	fn draw_regular(
		&mut self,
		pass: &mut wgpu::RenderPass<'_>,
		asset: &GpuAsset,
		caster: &Caster,
		instances: &wgpu::Buffer,
		range: Range<u32>,
	) {
		let is_cutout = caster.cutout.is_some();

		if self.vb1_deformed != Some(false) {
			pass.set_vertex_buffer(1, instances.slice(..));
			self.vb1_deformed = Some(false);
		}

		if self.vb0 != Some((caster.asset, caster.vertex_offset, is_cutout)) {
			pass.set_vertex_buffer(
				0,
				caster_vertex_slice(asset, caster.vertex_offset, is_cutout),
			);
			self.vb0 = Some((caster.asset, caster.vertex_offset, is_cutout));
		}

		if let (Some(offset), Some(skin)) = (caster.skin_offset, &asset.skin)
			&& self.skin != Some((caster.asset, offset))
		{
			pass.set_vertex_buffer(2, skin.slice(offset..));
			self.skin = Some((caster.asset, offset));
		}

		pass.draw_indexed(
			caster.first_index..caster.first_index + caster.index_count,
			0,
			range,
		);
	}
}

/// Computes `(is_cutout, hidden_side, variant)` for selecting a caster pipeline.
fn caster_pipeline_key(caster: &Caster, use_deformed: bool) -> (bool, u8, u8) {
	let is_cutout = caster.cutout.is_some();
	let hidden = if is_cutout { 0 } else { caster.hidden };
	let variant = match (is_cutout, use_deformed) {
		(false, true) => 2,
		(true, true) => 0,
		(_, false) => u8::from(caster.skin_offset.is_some()),
	};
	(is_cutout, hidden, variant)
}

/// Resolves the shadow-map render pipeline for `pipe_key`.
fn caster_pipeline_for(
	pipelines: &CasterPipelines,
	(is_cutout, hidden, variant): (bool, u8, u8),
) -> &wgpu::RenderPipeline {
	if is_cutout {
		&pipelines.cutout[usize::from(variant)]
	} else {
		&pipelines.solid[usize::from(hidden)][usize::from(variant)]
	}
}

/// Returns the vertex buffer slice for a regular shadow caster (48 B for cutouts,
/// packed 12 B position-only for solid casters).
fn caster_vertex_slice(asset: &GpuAsset, offset: u64, is_cutout: bool) -> wgpu::BufferSlice<'_> {
	const POSITION_STRIDE_RATIO: u64 = 4;
	const _: () =
		assert!(size_of::<Vertex>() == POSITION_STRIDE_RATIO as usize * size_of::<[f32; 3]>());

	if is_cutout {
		asset.vertices.slice(offset..)
	} else {
		asset.positions.slice(offset / POSITION_STRIDE_RATIO..)
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn caster(maps: u32, first_index: u32, x: f32) -> Caster {
		Caster {
			maps,
			asset: 0,
			cutout: None,
			hidden: 0,
			first_index,
			index_count: 30,
			vertex_count: 30,
			vertex_offset: 0,
			skin_offset: None,
			morphs: MorphSource::None,
			batchable: true,
			by_alpha: false,
			record: CasterRecord::new(&Mat4::from_translation(Vec3::X * x), [0, 0]),
		}
	}

	fn listed(casters: impl IntoIterator<Item = Caster>, maps: usize) -> CasterList {
		let mut list = CasterList::default();

		for caster in casters {
			list.push(caster);
		}

		list.batch(maps);
		list
	}

	#[test]
	fn each_map_draws_only_its_own_casters() {
		let list = listed(
			[
				caster(0b01, 0, 1.0),
				caster(0b10, 30, 2.0),
				caster(0b11, 60, 3.0),
			],
			2,
		);
		let drawn = |map: usize| -> Vec<u32> {
			list.draws[list.maps[map].clone()]
				.iter()
				.map(|draw| list.casters[draw.caster].first_index)
				.collect()
		};
		assert_eq!(drawn(0), [0, 60]);
		assert_eq!(drawn(1), [30, 60]);
		assert_eq!(list.totals(), (4, 40));
	}

	#[test]
	fn copies_of_a_primitive_share_a_draw_but_never_across_maps() {
		let mut posed = caster(0b11, 0, 4.0);
		posed.batchable = false;
		let list = listed([caster(0b11, 0, 1.0), caster(0b11, 0, 2.0), posed], 2);
		let instances: Vec<_> = list
			.draws
			.iter()
			.map(|draw| draw.instances.clone())
			.collect();
		assert_eq!(instances, [0..2, 2..3, 3..5, 5..6]);
	}

	/// Counts what a thread allocates while it asks for that.
	#[allow(unsafe_code)]
	#[cfg_attr(
		target_os = "android",
		expect(
			clippy::missing_const_for_thread_local,
			reason = "Android fallback TLS: rust-clippy#13422"
		)
	)]
	mod counted {
		use std::alloc::GlobalAlloc;
		use std::alloc::Layout;
		use std::alloc::System;
		use std::cell::Cell;

		thread_local! {
			static COUNT: Cell<Option<usize>> = const { Cell::new(None) };
		}

		struct Counting;

		#[global_allocator]
		static ALLOCATOR: Counting = Counting;

		fn count() {
			// A thread that is ending has no count left.
			let _ = COUNT.try_with(|count| count.set(count.get().map(|count| count + 1)));
		}

		// SAFETY: Every call goes on to `System` with its arguments unchanged, and
		// counting allocates nothing.
		unsafe impl GlobalAlloc for Counting {
			unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
				count();
				// SAFETY: The caller keeps the contract, which is the same.
				unsafe { System.alloc(layout) }
			}

			unsafe fn dealloc(&self, pointer: *mut u8, layout: Layout) {
				// SAFETY: `System` gave this pointer, for this layout.
				unsafe { System.dealloc(pointer, layout) }
			}

			unsafe fn realloc(&self, pointer: *mut u8, layout: Layout, size: usize) -> *mut u8 {
				count();
				// SAFETY: `System` gave this pointer, for this layout.
				unsafe { System.realloc(pointer, layout, size) }
			}
		}

		/// How often `work` allocates.
		pub fn allocations(work: impl FnOnce()) -> usize {
			COUNT.set(Some(0));
			work();
			COUNT.take().unwrap_or_default()
		}
	}

	#[test]
	fn a_frame_like_the_one_before_allocates_nothing() {
		let mut list = CasterList::default();
		let mut frame = || {
			list.clear();

			for index in (0..500).rev() {
				list.push(caster(1 + index % 7, index % 90 * 30, index as f32));
			}

			list.batch(3);
		};
		assert!(counted::allocations(&mut frame) > 0);
		assert_eq!(counted::allocations(&mut frame), 0);
	}

	#[test]
	fn a_volume_can_leave_out_what_is_too_near() {
		let at = |z: f32| Aabb {
			min: Vec3::new(0.0, 0.0, z) - 0.5,
			max: Vec3::new(0.0, 0.0, z) + 0.5,
		};
		let volume = CasterVolume::sun_on_slice(&slice(), Vec3::NEG_Z, 0.0);
		let beyond = volume.beyond(Vec3::NEG_Z, 40.0);
		assert_eq!(
			[-30.0, -39.8, -90.0].map(|z| volume.holds(&at(z))),
			[true; 3]
		);
		assert_eq!(
			[-30.0, -39.8, -90.0].map(|z| beyond.holds(&at(z))),
			[false, true, true]
		);

		// Either volume of a map is enough to be drawn there.
		let mut volumes = CasterVolumes::default();
		volumes.push(CasterVolume::spot(&Mat4::IDENTITY));
		volumes.push(CasterVolume::spot(&Mat4::IDENTITY));
		volumes.widen(beyond);
		assert_eq!(volumes.all(), 0b11);
		assert_eq!(
			[-30.0, -90.0].map(|z| volumes.holding(&at(z))),
			[0b00, 0b10]
		);
	}

	#[test]
	fn the_sun_reaches_casters_that_are_nearer_to_it_than_the_map_begins() {
		// Looking down from 10 m, over 4 m, to 20 m below that.
		let view = Mat4::from_translation(Vec3::NEG_Y * 10.0);
		let down = Mat4::from_quat(glam::Quat::from_rotation_x(std::f32::consts::FRAC_PI_2));
		let map = glam::camera::rh::proj::directx::orthographic(-2.0, 2.0, -2.0, 2.0, 0.0, 20.0)
			* down * view;
		let at = |x: f32, y: f32, z: f32| Aabb {
			min: Vec3::new(x, y, z) - 0.5,
			max: Vec3::new(x, y, z) + 0.5,
		};
		let from_map = map.inverse();
		let corners = std::array::from_fn(|index| {
			let side = |bit: usize| if index & bit == 0 { -1.0 } else { 1.0 };
			let end = if index < 4 { 0.0 } else { 1.0 };
			from_map.transform_point3(Vec3::new(side(1), side(2), end))
		});

		let sun = CasterVolume::sun_on_slice(&corners, Vec3::Y, 0.0);
		let spot = CasterVolume::spot(&map);
		let far_up = at(0.0, 500.0, 0.0);
		assert!(sun.holds(&far_up), "however far toward the sun");
		assert!(!spot.holds(&far_up), "but not behind a lamp");

		for volume in [sun, spot] {
			assert!(volume.holds(&at(0.0, 0.0, 0.0)));
			assert!(!volume.holds(&at(0.0, -12.0, 0.0)), "past what it shades");

			for [x, z] in [[4.0, 0.0], [-4.0, 0.0], [0.0, 4.0], [0.0, -4.0]] {
				assert!(!volume.holds(&at(x, 0.0, z)), "beside it at {x}, {z}");
			}
		}
	}

	/// Morph weights over 1 push vertices past the bounds a file gives, so such a
	/// caster is drawn in every map rather than lost from one.
	#[test]
	fn a_caster_of_unknown_size_is_in_every_map() {
		let mut volumes = CasterVolumes::default();
		assert_eq!(volumes.all(), 0);

		for _ in 0..3 {
			volumes.push(CasterVolume::spot(&Mat4::IDENTITY));
		}

		assert_eq!(volumes.all(), 0b111);
	}

	/// The slice from 10 to 20 m ahead of a view along -z, 90° each way.
	fn slice() -> [Vec3; 8] {
		std::array::from_fn(|index| {
			let depth = if index < 4 { 10.0 } else { 20.0 };
			let side = |bit: usize| if index & bit == 0 { -depth } else { depth };
			Vec3::new(side(1), side(2), -depth)
		})
	}

	#[test]
	fn a_slice_is_shaded_only_from_between_it_and_the_sun() {
		let corners = slice();
		let at = |x: f32, y: f32, z: f32| Aabb {
			min: Vec3::new(x, y, z) - 0.5,
			max: Vec3::new(x, y, z) + 0.5,
		};
		let low = Vec3::new(0.0, 0.1, -1.0).normalize();
		let volume = CasterVolume::sun_on_slice(&corners, low, 0.0);

		assert!(volume.holds(&at(0.0, 0.0, -15.0)), "what is in it");
		assert!(
			volume.holds(&at(0.0, 30.0, -250.0)),
			"what is far behind it"
		);
		assert!(!volume.holds(&at(0.0, 0.0, -5.0)), "not what is before it");
		assert!(!volume.holds(&at(0.0, 0.0, -250.0)), "not what is too low");
		assert!(
			!volume.holds(&at(40.0, 0.0, -20.0)),
			"not what is beside it"
		);

		let high = CasterVolume::sun_on_slice(&corners, Vec3::Y, 0.0);
		assert!(high.holds(&at(0.0, 90.0, -15.0)));
		assert!(!high.holds(&at(0.0, 90.0, -5.0)));
		assert!(!high.holds(&at(0.0, -21.0, -15.0)));
		let wider = CasterVolume::sun_on_slice(&corners, Vec3::Y, 5.0);
		assert!(wider.holds(&at(0.0, 90.0, -5.0)));
	}

	/// The planes must never lose a caster, whichever way the sun and the view
	/// are turned: a point drawn out of the slice toward the sun is inside.
	#[test]
	fn no_direction_of_the_sun_loses_a_caster() {
		let corners = slice();

		for step in 0..2_000_u32 {
			let random = |salt: u32| {
				let word = (step * 7 + salt).wrapping_mul(0x9E37_79B1);
				f64::from(word ^ (word >> 15)) as f32 / u32::MAX as f32
			};
			let toward = Vec3::new(random(1) - 0.5, random(2) - 0.5, random(3) - 0.5);
			let Some(toward) = toward.try_normalize() else {
				continue;
			};
			let near = corners[0]
				.lerp(corners[1], random(4))
				.lerp(corners[2].lerp(corners[3], random(4)), random(5));
			let far = corners[4]
				.lerp(corners[5], random(4))
				.lerp(corners[6].lerp(corners[7], random(4)), random(5));

			let caster = near.lerp(far, random(6)) + toward * random(0) * 300.0;
			let bounds = Aabb {
				min: caster - 0.01,
				max: caster + 0.01,
			};
			let volume = CasterVolume::sun_on_slice(&corners, toward, 0.0);
			assert!(volume.holds(&bounds), "{caster} toward {toward}");
		}
	}
}
