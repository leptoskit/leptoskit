//! What a renderer keeps of the models it draws, from one frame to the next.
//!
//! Most of a scene looks the same in every frame but for where it is seen from.
//! So each part of a model is worked out when the model changes, and a frame
//! only finds the parts in view and puts them in order.
//!
//! A model with a skin or morph targets writes its pose in the frame's data, so
//! it is worked out in every frame that shows anything new. And under ink,
//! relief print, or soft shadows, how a part looks depends on how large it is in
//! each view, so [`FrameScratch::build`] keeps nothing of such a scene.

use std::collections::BTreeSet;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

use glam::Mat4;

use super::Draw;
use super::FrameScratch;
use super::NONE;
use super::Sight;
use super::ViewParams;
use super::instance_record;
use super::is_blended;
use super::part_ink;
use super::shadow_record;
use crate::asset::Aabb;
use crate::asset::AlphaMode;
use crate::asset::Asset;
use crate::asset::InkVertex;
use crate::asset::Primitive;
use crate::asset::SkinVertex;
use crate::asset::Vertex;
use crate::casters::CasterVolumes;
use crate::casters::Mark;
use crate::casters::Within;
use crate::changes::NodeMap;
use crate::changes::Viewer;
use crate::gpu::Coverage;
use crate::gpu::Gpu;
use crate::gpu::MeshClass;
use crate::gpu::Shared;
use crate::gpu::Variant;
use crate::morph_sums::MorphSource;
use crate::protocol::Ink;
use crate::protocol::NodeId;
use crate::upload::Growable;
use crate::upload::InstanceRecord;
use crate::world::Instance;
use crate::world::World;

mod casting;
use casting::Casting;

/// How many parts are looked for in one step, when none or all of them are in
/// view.
const BLOCK: usize = 32;

/// Set in the index of an [`Item`] of this frame, to tell it from a kept part.
const POSED: u32 = 1 << 31;

/// How many bytes an instance has.
const RECORD: usize = size_of::<InstanceRecord>();

/// Compact invalidation bitmask separating static geometry, views, shadow casters,
/// and soft shadow rebuilds.
#[derive(Clone, Copy, Default)]
pub(super) struct Dirty(u8);

impl Dirty {
	const STATIC: u8 = 1 << 0;
	const VIEWS: u8 = 1 << 1;
	const CASTS: u8 = 1 << 2;
	pub(super) const CASTING: u8 = 1 << 3;
	const STATIC_SHADOWS: u8 = 1 << 4;

	#[inline]
	fn has(self, bits: u8) -> bool {
		self.0 & bits != 0
	}

	#[inline]
	fn set(&mut self, bits: u8) {
		self.0 |= bits;
	}

	#[inline]
	fn clear(&mut self, bits: u8) {
		self.0 &= !bits;
	}

	#[inline]
	pub(super) fn take(&mut self, bit: u8) -> bool {
		let had = self.0 & bit != 0;
		self.0 &= !bit;
		had
	}
}

/// The models of one scene, by node, and their parts.
#[derive(Default)]
pub(super) struct Kept {
	viewer: Viewer,
	/// The nodes to look at in this frame.
	changed: Vec<NodeId>,
	models: NodeMap<Model>,
	/// The models that are posed in every frame, in the order they are drawn.
	posed: BTreeSet<NodeId>,
	/// What shows each of [`FrameScratch::assets`].
	uses: Vec<Use>,
	groups: Vec<Group>,
	group_index: HashMap<Batch, u32>,
	/// The groups of assets that are gone.
	idle_groups: Vec<u32>,
	/// Whether the groups' ranks are out of date.
	unranked: bool,

	// The parts, each kind of data on its own: a frame reads the bounds of all
	// of them and the rest of few.
	bounds: Vec<Aabb>,
	tags: Vec<Tag>,
	records: Vec<InstanceRecord>,
	/// What each part that casts adds to the marks of its shadow maps.
	marks: Vec<Mark>,
	blocks: Vec<Block>,
	/// The blocks a part changed in.
	stale_blocks: Vec<u32>,
	/// The first places of models that are gone, by how many parts each had.
	idle_places: HashMap<usize, Vec<usize>>,
	/// How many parts there are to see.
	shown: usize,
	/// The views that see each part, a bit for each, where the last frame drew it.
	seen_by: Vec<u8>,
	/// Each kept part's base ink weight before view-size outline culling.
	base_ink: Vec<f32>,
	/// Whether each kept part is outlined in the current views.
	outlined: Vec<bool>,

	/// What the frame draws, in order. Each number is, from its highest bits, a
	/// group's rank, the depth, the node, and the part.
	opaque: Vec<u128>,
	/// The same from the depth on, farthest first.
	transparent: Vec<u128>,
	/// Cached sorted static keys reused across frames where only posed characters move.
	static_opaque: Vec<u128>,
	static_transparent: Vec<u128>,
	/// Per-frame posed keys sorted separately and linearly merged with static keys.
	posed_opaque: Vec<u128>,
	posed_transparent: Vec<u128>,
	/// Reusable scratch buffer for `build_posed` group mappings.
	posed_groups: Vec<(NodeId, u32)>,
	/// Reusable scratch buffer for posed model soft shadows `(node, bounds, ground)`.
	posed_shadows: Vec<(NodeId, Aabb, f32)>,
	/// Cached static models eligible for soft ground-disc shadows, sorted by `NodeId`.
	static_shadows: Vec<(NodeId, Aabb, f32)>,
	/// Reusable scratch for coalesced dirty instance upload spans.
	dirty_runs: Vec<Range<usize>>,
	/// The views, viewports, shadow maps, soft shadow opacity, and ink of the last frame.
	views: Vec<[Mat4; 2]>,
	viewports: Vec<[f32; 4]>,
	casts: CasterVolumes,
	soft_shadow: f32,
	reflection_min_px: f32,
	ink: Option<Ink>,
	/// Fine-grained invalidation flags separating static geometry from posed updates.
	pub(super) dirty: Dirty,

	/// How many frames were not like the one before them.
	frames: u32,
	/// The one of those that each part last changed in.
	changed_in: Vec<u32>,
	/// The part, or the [`POSED`] item, that each instance on the GPU is of.
	instances: Vec<u32>,
	pub(super) casting: Casting,
}

/// A model that is shown.
struct Model {
	/// Where its asset is in memory.
	asset: usize,
	/// Its parts are here and in the places after it.
	start: usize,
	/// World-space union of all visible parts of this model, for soft shadows.
	bounds: Aabb,
	/// Ground Y height (`node.world.w_axis.y`), for soft shadows.
	ground: f32,
	/// Whether this model casts a soft shadow when CSM is disabled.
	cast_shadow: bool,
}

/// An asset, and the nodes that show it.
struct Use {
	/// Held so that no other asset can take its address.
	asset: Arc<Asset>,
	nodes: BTreeSet<NodeId>,
	/// How many parts it has.
	parts: usize,
	/// Whether it has a skin or morph targets.
	posed: bool,
}

/// What parts share when one draw call can draw them all.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Batch {
	variant: Variant,
	/// Where the asset is in memory.
	asset: usize,
	material: usize,
	first_index: u32,
	base_vertex: u32,
	skin_base: Option<u32>,
	morphs: MorphSource,
}

struct Group {
	batch: Batch,
	index_count: u32,
	/// Where the asset is in [`FrameScratch::assets`].
	slot: usize,
	/// Whether the primitive has boundary edges (cannot back-face cull shadows).
	open_edges: bool,
	/// Its place in the order that groups are drawn in.
	rank: u32,
	/// Which of [`Casting::list`]'s kinds its parts are.
	casts_as: usize,
}

#[derive(Clone, Copy)]
struct Tag {
	/// The group the part is in, or [`NONE`] in a place with nothing to see.
	group: u32,
	node: NodeId,
	casts: bool,
	can_outline: bool,
}

impl Tag {
	const EMPTY: Self = Self {
		group: NONE,
		node: NodeId(0),
		casts: false,
		can_outline: false,
	};
}

/// The parts in [`BLOCK`] places in a row.
#[derive(Clone, Copy)]
struct Block {
	bounds: Aabb,
	stale: bool,
	/// Whether a part in it has bounds that say nothing about where it is.
	unsure: bool,
}

impl Block {
	const EMPTY: Self = Self {
		bounds: Aabb::EMPTY,
		stale: false,
		unsure: false,
	};

	/// The block of the parts with these tags and bounds.
	fn of_parts(tags: &[Tag], bounds: &[Aabb]) -> Self {
		let mut block = Self::EMPTY;
		let shown = tags.iter().zip(bounds).filter(|(tag, _)| tag.group != NONE);

		for (_, bounds) in shown {
			block.bounds = block.bounds.union(*bounds);
			block.unsure |= !bounds.min.is_finite() || !bounds.max.is_finite();
		}

		block
	}

	/// The views, then the shadow maps, that all of its parts are in and that
	/// some may be in, a bit for each.
	fn within(&self, sight: &Sight<'_>) -> ((u8, u8), (u32, u32)) {
		if self.unsure {
			return ((0, u8::MAX), (0, sight.casts.all()));
		}

		if self.bounds.is_empty() {
			return ((0, 0), (0, 0));
		}

		(sight.holds(&self.bounds), sight.casts.around(&self.bounds))
	}
}

/// A node of a model that is shown, with what is drawn there.
struct Limb<'a> {
	id: NodeId,
	instance: &'a Instance,
	asset: &'a Arc<Asset>,
	/// Where the asset is in [`FrameScratch::assets`].
	slot: usize,
	/// Uploaded GPU asset for per-primitive plain-colour and material queries.
	gpu_asset: &'a crate::upload::GpuAsset,
	/// Which of the asset's nodes it is.
	index: usize,
	/// What [`Plots::of`](super::plots::Plots::of) says of the model.
	plot: u32,
}

impl Sight<'_> {
	/// The views that see everything inside `bounds`, and those that may see some
	/// of it, a bit for each.
	fn holds(&self, bounds: &Aabb) -> (u8, u8) {
		let (mut wholly, mut partly) = (0, 0);

		for (index, frustum) in self.frustums[..self.views].iter().enumerate() {
			match Within::new(&frustum.0, bounds) {
				Within::Wholly => wholly |= 1 << index,
				Within::Partly => partly |= 1 << index,
				Within::Outside => {}
			}
		}

		(wholly, partly)
	}

	/// Which of `views` see `bounds`.
	fn seen_by(&self, views: u8, bounds: &Aabb) -> u8 {
		let mut seen = 0;

		for (index, frustum) in self.frustums[..self.views].iter().enumerate() {
			let view = 1 << index;

			if views & view != 0 && frustum.sees(bounds) {
				seen |= view;
			}
		}

		seen
	}
}

/// A number that orders as [`f32::total_cmp`] does.
fn in_order(depth: f32) -> u32 {
	let bits = depth.to_bits();
	let flip = ((bits.cast_signed() >> 31).cast_unsigned() >> 1) | 0x8000_0000;
	bits ^ flip
}

fn key(rank: u32, depth: u32, node: NodeId, index: u32) -> u128 {
	(u128::from(rank) << 96)
		| (u128::from(depth) << 64)
		| (u128::from(node.0) << 32)
		| u128::from(index)
}

impl Kept {
	/// Has the next frame start over.
	pub(super) fn forget(&mut self) {
		if self.viewer.has_looked() {
			*self = Self::default();
		}
	}

	/// Whether a frame of `views`, with shadow maps around `casts` and soft
	/// shadow opacity `soft_shadow`, would come out as the last one did.
	fn is_still(
		&mut self,
		views: &[ViewParams],
		casts: &CasterVolumes,
		soft_shadow: f32,
		reflection_min_px: f32,
	) -> bool {
		let matrices = views.iter().map(|view| [view.view, view.projection]);
		let viewports = views.iter().map(|view| view.viewport);
		let views_changed = !matrices.clone().eq(self.views.iter().copied())
			|| !viewports.clone().eq(self.viewports.iter().copied())
			|| self.reflection_min_px.to_bits() != reflection_min_px.to_bits();
		let casts_changed = self.casts != *casts;
		let shadow_changed = self.soft_shadow.to_bits() != soft_shadow.to_bits();

		if self.changed.is_empty() && !views_changed && !casts_changed && !shadow_changed {
			return true;
		}

		if views_changed {
			self.views.clear();
			self.views.extend(matrices);
			self.viewports.clear();
			self.viewports.extend(viewports);
			self.reflection_min_px = reflection_min_px;
			self.dirty.set(Dirty::VIEWS);
		}

		if casts_changed {
			self.casts.copy_from(casts);
			self.dirty.set(Dirty::CASTS);
		}

		self.soft_shadow = soft_shadow;
		false
	}

	/// The first of `parts` places in a row.
	fn reserve(&mut self, parts: usize) -> usize {
		if let Some(start) = self.idle_places.get_mut(&parts).and_then(Vec::pop) {
			return start;
		}

		let start = self.tags.len();
		let end = start + parts;
		self.bounds.resize(end, Aabb::EMPTY);
		self.tags.resize(end, Tag::EMPTY);
		self.records.resize(end, InstanceRecord::default());
		self.marks.resize(end, Mark::default());
		self.changed_in.resize(end, 0);
		self.seen_by.resize(end, 0);
		self.base_ink.resize(end, 0.0);
		self.outlined.resize(end, false);
		self.blocks.resize(end.div_ceil(BLOCK), Block::EMPTY);
		start
	}

	/// Puts a part in its place, or nothing.
	fn put(&mut self, place: usize, tag: Tag, bounds: Aabb) {
		self.shown -= usize::from(self.tags[place].group != NONE);
		self.shown += usize::from(tag.group != NONE);
		self.tags[place] = tag;
		self.bounds[place] = bounds;
		self.changed_in[place] = self.frames;
		self.dirty.set(Dirty::STATIC | Dirty::STATIC_SHADOWS);
		let block = place / BLOCK;

		if !std::mem::replace(&mut self.blocks[block].stale, true) {
			self.stale_blocks.push(block as u32);
		}
	}

	fn update_blocks(&mut self) {
		for index in self.stale_blocks.drain(..) {
			let start = index as usize * BLOCK;
			let places = start..(start + BLOCK).min(self.tags.len());
			self.blocks[index as usize] =
				Block::of_parts(&self.tags[places.clone()], &self.bounds[places]);
		}
	}

	/// Works out a part that is shown, and puts it in its place, returning its bounds.
	fn write_part(&mut self, place: usize, limb: &Limb<'_>, primitive: &Primitive) -> Aabb {
		let world = limb.instance.world[limb.index];
		let overrides = &limb.instance.overrides[limb.index];
		let material = &limb.asset.materials[primitive.material];
		let gpu_material = &limb.gpu_asset.materials[primitive.material];
		let blend = is_blended(material, overrides);
		let class = MeshClass::of(material, gpu_material);
		let coverage = if !blend && !class.is_ground() && gpu_material.masked {
			Coverage::Masked
		} else {
			Coverage::Solid
		};
		let last = self.tags[place].group;
		let ink = part_ink(overrides, material, blend, self.ink.as_ref());
		let units = if self.ink.is_some() {
			limb.asset.units.get(limb.index).copied().unwrap_or(1.0)
		} else {
			0.0
		};
		let record = instance_record(overrides, material, world, [limb.plot, NONE], ink, units);
		let varyings = if class.is_ground() {
			crate::gpu::Varyings::Full
		} else {
			let plain_colors = limb
				.gpu_asset
				.primitive_plain_colors(primitive.base_vertex, primitive.vertex_count);
			gpu_material.varyings(plain_colors, record.is_plain())
		};
		let batch = Batch {
			variant: Variant {
				coverage,
				class,
				skinned: false,
				blend,
				double_sided: material.double_sided,
				mirrored: world.determinant() < 0.0,
				probes: false,
				varyings,
			},
			asset: Arc::as_ptr(limb.asset) as usize,
			material: primitive.material,
			first_index: primitive.first_index,
			base_vertex: primitive.base_vertex,
			skin_base: None,
			morphs: MorphSource::None,
		};
		let tag = Tag {
			group: self.group(
				last,
				batch,
				primitive.index_count,
				limb.slot,
				primitive.has_open_edges,
			),
			node: limb.id,
			casts: limb.instance.cast_shadow && !blend,
			can_outline: !blend
				&& material.alpha == AlphaMode::Opaque
				&& self.ink.is_some_and(|ink| ink.width > 0.0),
		};
		let bounds = primitive.bounds.transformed(&world);
		self.put(place, tag, bounds);
		self.base_ink[place] = if blend { 0.0 } else { ink[3] };
		self.outlined[place] = false;
		self.records[place] = record;
		self.mark_part(place, limb.gpu_asset.id);
		bounds
	}

	/// The group that the part at `place` is in, or [`NONE`].
	pub(super) fn group_of(&self, place: usize) -> u32 {
		self.tags[place].group
	}

	/// How the part at `place` is drawn, if there is one.
	pub(super) fn record_of(&self, place: usize) -> Option<&InstanceRecord> {
		(self.group_of(place) != NONE).then(|| &self.records[place])
	}

	/// A draw of the part at `place`, if the first view sees it and nothing through
	/// it.
	pub(super) fn draw_seen(&self, place: usize, sight: &Sight<'_>) -> Option<Draw> {
		let group = self.groups.get(self.group_of(place) as usize)?;
		let seen = sight.seen_by(1, &self.bounds[place]) != 0;
		(seen && !group.batch.variant.blend).then(|| group.draw(0, 1))
	}

	/// The group of `batch`, which is `last` more often than not.
	fn group(
		&mut self,
		last: u32,
		batch: Batch,
		index_count: u32,
		slot: usize,
		open_edges: bool,
	) -> u32 {
		if self
			.groups
			.get(last as usize)
			.is_some_and(|group| group.batch == batch)
		{
			return last;
		}

		if let Some(group) = self.group_index.get(&batch) {
			return *group;
		}

		let group = Group {
			batch,
			index_count,
			slot,
			open_edges,
			rank: 0,
			casts_as: 0,
		};
		let index = if let Some(index) = self.idle_groups.pop() {
			self.groups[index as usize] = group;
			index
		} else {
			self.groups.push(group);
			self.groups.len() as u32 - 1
		};

		self.group_index.insert(batch, index);
		self.unranked = true;
		index
	}

	/// Orders the groups as a renderer that had only just seen the scene would:
	/// by pipeline, then by which asset the first node shows, then by material
	/// and mesh.
	fn rank_groups(&mut self) {
		if !std::mem::take(&mut self.unranked) {
			return;
		}

		let mut slots: Vec<usize> = (0..self.uses.len()).collect();
		slots.sort_unstable_by_key(|slot| self.uses[*slot].nodes.first());
		let mut asset_ranks = vec![0; slots.len()];

		for (rank, slot) in slots.into_iter().enumerate() {
			asset_ranks[slot] = rank;
		}

		let mut order: Vec<u32> = self.group_index.values().copied().collect();
		order.sort_unstable_by_key(|index| {
			let Group { batch, slot, .. } = &self.groups[*index as usize];
			(
				batch.variant,
				asset_ranks[*slot],
				batch.material,
				batch.first_index,
				batch.base_vertex,
				batch.skin_base,
				batch.morphs,
			)
		});

		for (rank, index) in order.into_iter().enumerate() {
			self.groups[index as usize].rank = rank as u32;
		}

		self.dirty.set(Dirty::STATIC);
		self.sort_casters();
	}

	/// Refreshes cached static visibility and/or shadow casters only for what changed.
	fn look(&mut self, sight: &Sight<'_>) {
		let need_seen = self.dirty.has(Dirty::STATIC | Dirty::VIEWS);
		let need_casts = self.dirty.has(Dirty::STATIC | Dirty::CASTS);

		if !need_seen && !need_casts {
			return;
		}

		self.update_blocks();

		if need_seen {
			self.static_opaque.clear();
			self.static_transparent.clear();
		}

		if need_casts {
			self.casting.parts.clear();
			self.dirty.set(Dirty::CASTING);
		}

		for index in 0..self.blocks.len() {
			let (views, maps) = self.blocks[index].within(sight);
			let start = index * BLOCK;
			let places = start..(start + BLOCK).min(self.tags.len());

			if need_casts && maps != (0, 0) {
				self.find_casters(sight.casts, places.clone(), maps);
			}

			if need_seen && views != (0, 0) {
				self.find_seen(sight, places, views);
			}
		}

		if need_seen {
			self.static_opaque.sort_unstable();
			self.static_transparent.sort_unstable();
			self.dirty.clear(Dirty::VIEWS);
		}

		if need_casts {
			self.dirty.clear(Dirty::CASTS);
		}

		self.dirty.clear(Dirty::STATIC);
	}

	/// Rebuilds the sorted list of static models that cast soft ground shadows.
	fn rebuild_static_shadows(&mut self) {
		if !self.dirty.take(Dirty::STATIC_SHADOWS) {
			return;
		}

		self.static_shadows.clear();

		for (&id, model) in &self.models {
			if model.cast_shadow && !model.bounds.is_empty() && !self.posed.contains(&id) {
				self.static_shadows.push((id, model.bounds, model.ground));
			}
		}

		self.static_shadows.sort_unstable_by_key(|(id, _, _)| *id);
	}

	/// Lists which of the parts in `places` are in view. All of them are in the
	/// views in `wholly`, and some may be in those in `partly`.
	fn find_seen(&mut self, sight: &Sight<'_>, places: Range<usize>, (wholly, partly): (u8, u8)) {
		for place in places {
			let (tag, bounds) = (self.tags[place], self.bounds[place]);

			if tag.group == NONE {
				continue;
			}

			let mut views = wholly | sight.seen_by(partly, &bounds);

			if views & 0b10 != 0 && !sight.reflection_keeps(&bounds) {
				views &= !0b10;
			}

			if views == 0 {
				continue;
			}

			self.seen_by[place] = views;
			self.update_part_ink(place, &bounds, tag, sight);
			let depth = sight.depth(&bounds);
			let group = &self.groups[tag.group as usize];
			let depth = in_order(depth);

			if group.batch.variant.blend {
				self.static_transparent
					.push(key(0, !depth, tag.node, place as u32));
			} else {
				let rank = (group.rank << 4) | u32::from(views & 0x0f);
				self.static_opaque
					.push(key(rank, depth, tag.node, place as u32));
			}
		}
	}

	/// Updates view-dependent outline culling for a kept part under ink styles,
	/// marking its instance record dirty only when its effective ink weight flips.
	fn update_part_ink(&mut self, place: usize, bounds: &Aabb, tag: Tag, sight: &Sight<'_>) {
		if self.ink.is_none() {
			self.outlined[place] = false;
			return;
		}

		let weight = self.base_ink[place];
		let inked = weight > 0.0 && sight.worth_outlining(bounds, weight);
		let effective = if inked { weight } else { 0.0 };

		if self.records[place].ink[3].to_bits() != effective.to_bits() {
			self.records[place].ink[3] = effective;
			self.changed_in[place] = self.frames;
		}

		self.outlined[place] = inked && tag.can_outline;
	}

	/// Lists a posed item of `group` that is in view.
	fn list_posed(&mut self, group: u32, views: u8, depth: f32, node: NodeId, index: u32) {
		let group = &self.groups[group as usize];
		let depth = in_order(depth);

		if group.batch.variant.blend {
			self.posed_transparent.push(key(0, !depth, node, index));
		} else {
			let rank = (group.rank << 4) | u32::from(views & 0x0f);
			self.posed_opaque.push(key(rank, depth, node, index));
		}
	}

	/// Lists which of the parts in `places` cast a shadow. All of them are in the
	/// maps in `wholly`, and some may be in those in `partly`.
	fn find_casters(
		&mut self,
		casts: &CasterVolumes,
		places: Range<usize>,
		(wholly, partly): (u32, u32),
	) {
		for place in places {
			if !self.tags[place].casts {
				continue;
			}

			let bounds = &self.bounds[place];
			let maps = (wholly | casts.holding_of(partly, bounds)) & casts.large_enough(bounds);

			if maps != 0 {
				self.casting.parts.push((place as u32, maps));
			}
		}
	}
}

impl Use {
	fn of(asset: &Arc<Asset>) -> Self {
		let meshes = asset.nodes.iter().filter_map(|node| node.mesh);
		let mut primitives = meshes
			.clone()
			.flat_map(|mesh| &asset.meshes[mesh].primitives);

		Self {
			nodes: BTreeSet::new(),
			parts: primitives.clone().count(),
			posed: primitives
				.any(|primitive| primitive.skin_base.is_some() || primitive.morph.is_some()),
			asset: Arc::clone(asset),
		}
	}
}

impl FrameScratch {
	/// Brings what is kept up to date with `world`, and returns whether that
	/// leaves anything new to draw from `views`.
	pub(super) fn follow(
		&mut self,
		world: &mut World,
		shared: &Shared,
		gpu: &Gpu,
		views: &[ViewParams],
		casts: &CasterVolumes,
		reflection_min_px: f32,
	) -> bool {
		let mut changed = std::mem::take(&mut self.kept.changed);
		let style_ink = world.settings.style.ink;
		let same_world = world.take_redraws(&mut self.kept.viewer, &mut changed);

		if !same_world || self.kept.ink != style_ink {
			self.kept = Kept {
				viewer: std::mem::take(&mut self.kept.viewer),
				ink: style_ink,
				..Kept::default()
			};
			self.assets.clear();
			self.asset_index.clear();
			self.plots.clear();
			changed.clear();
			changed.extend(world.nodes.keys());
			changed.sort_unstable();
			// Not even an empty scene is one that was drawn before.
			self.kept.views.push([Mat4::NAN; 2]);
			self.kept
				.dirty
				.set(Dirty::STATIC | Dirty::VIEWS | Dirty::CASTS);
		}

		for &id in &changed {
			let shown = world.nodes.get(&id).filter(|node| !node.hidden);
			let model = shown.and_then(|node| {
				let instance = node.instance.as_ref()?;
				Some((node.world.w_axis.y, instance, instance.asset.as_ref()?))
			});

			match model {
				Some((ground, instance, asset)) => {
					self.keep(shared, gpu, id, ground, instance, asset);
				}
				None => self.drop_model(id),
			}
		}

		let soft_shadow = if casts.is_empty() {
			world.settings.light.shadow
		} else {
			0.0
		};
		self.kept.changed = changed;
		!self
			.kept
			.is_still(views, casts, soft_shadow, reflection_min_px)
	}

	/// Works out the model at `id`.
	fn keep(
		&mut self,
		shared: &Shared,
		gpu: &Gpu,
		id: NodeId,
		ground: f32,
		instance: &Instance,
		asset: &Arc<Asset>,
	) {
		let address = Arc::as_ptr(asset) as usize;

		if let Some(model) = self.kept.models.get(&id)
			&& model.asset == address
		{
			let start = model.start;
			self.plots.put(id, instance);

			if !self.kept.posed.contains(&id) {
				let bounds = self.write_parts(id, instance, asset, start);

				if let Some(model) = self.kept.models.get_mut(&id) {
					model.bounds = bounds;
					model.ground = ground;
					model.cast_shadow = instance.cast_shadow;
				}
			}

			return;
		}

		let is_sudden = self.moved.is_sudden;
		self.drop_model(id);

		// It does not go: another one stands in for it.
		if instance.was.is_some() {
			self.moved.is_sudden = is_sudden;
		}

		self.plots.put(id, instance);
		let slot = self.asset_slot(shared, gpu, asset);

		if slot == self.kept.uses.len() {
			self.kept.uses.push(Use::of(asset));
			self.kept.unranked = true;
		}

		let used = &mut self.kept.uses[slot];
		// An asset's place in the order is that of its first node.
		self.kept.unranked |= used.nodes.first().is_none_or(|first| id < *first);
		used.nodes.insert(id);
		let (start, bounds) = if used.posed {
			self.kept.posed.insert(id);
			(0, Aabb::EMPTY)
		} else {
			let parts = used.parts;
			let start = self.kept.reserve(parts);
			let bounds = self.write_parts(id, instance, asset, start);
			(start, bounds)
		};

		self.kept.models.insert(
			id,
			Model {
				asset: address,
				start,
				bounds,
				ground,
				cast_shadow: instance.cast_shadow,
			},
		);
	}

	fn drop_model(&mut self, id: NodeId) {
		let Some(model) = self.kept.models.remove(&id) else {
			return;
		};
		self.plots.remove(id);
		let Some(&slot) = self.asset_index.get(&model.asset) else {
			return;
		};
		let used = &mut self.kept.uses[slot];
		self.kept.unranked |= used.nodes.first() == Some(&id);
		used.nodes.remove(&id);
		let unused = used.nodes.is_empty();

		if !self.kept.posed.remove(&id) {
			let parts = used.parts;

			for place in model.start..model.start + parts {
				self.moved.note(place, self.kept.record_of(place), None);
				self.kept.put(place, Tag::EMPTY, Aabb::EMPTY);
			}

			self.kept
				.idle_places
				.entry(parts)
				.or_default()
				.push(model.start);
		}

		if unused {
			self.drop_asset(slot);
		}
	}

	/// Lets go of an asset nothing shows any more. The last one takes its place.
	fn drop_asset(&mut self, slot: usize) {
		let gone = Arc::as_ptr(&self.kept.uses.swap_remove(slot).asset) as usize;
		self.assets.swap_remove(slot);
		self.asset_index.remove(&gone);
		let last = self.kept.uses.len();

		if let Some(moved) = self.kept.uses.get(slot) {
			self.asset_index
				.insert(Arc::as_ptr(&moved.asset) as usize, slot);
		}

		let (groups, idle) = (&mut self.kept.groups, &mut self.kept.idle_groups);
		self.kept.group_index.retain(|batch, index| {
			if batch.asset == gone {
				idle.push(*index);
				return false;
			}

			let group = &mut groups[*index as usize];

			if group.slot == last {
				group.slot = slot;
			}

			true
		});
	}

	/// Writes the parts of a model without a pose in the places from `start`,
	/// returning the union of its visible part bounds.
	fn write_parts(
		&mut self,
		id: NodeId,
		instance: &Instance,
		asset: &Arc<Asset>,
		start: usize,
	) -> Aabb {
		let slot = self.asset_index[&(Arc::as_ptr(asset) as usize)];
		let plot = self.plots.of(id);
		let mut places = start..;
		let mut model_bounds = Aabb::EMPTY;

		for (index, node) in asset.nodes.iter().enumerate() {
			let Some(mesh) = node.mesh else {
				continue;
			};
			let hidden = instance.hidden[index] || instance.overrides[index].opacity <= 0.0;
			let limb = Limb {
				id,
				instance,
				asset,
				slot,
				gpu_asset: &self.assets[slot],
				index,
				plot,
			};

			for (primitive, place) in asset.meshes[mesh].primitives.iter().zip(&mut places) {
				let last = self.kept.record_of(place).copied();

				if hidden {
					self.kept.put(place, Tag::EMPTY, Aabb::EMPTY);
				} else {
					model_bounds =
						model_bounds.union(self.kept.write_part(place, &limb, primitive));
				}

				let now = self.kept.record_of(place);

				if let Some(was) = instance.was.as_ref().filter(|_| last.is_none()) {
					self.moved.note_turned(place, &was[index], now);
				} else {
					self.moved.note(place, last.as_ref(), now);
				}
			}
		}

		model_bounds
	}

	/// Finds what `sight` sees, and orders it.
	pub(super) fn build_kept(
		&mut self,
		world: &World,
		shared: &Shared,
		gpu: &Gpu,
		sight: &Sight<'_>,
	) {
		self.kept.posed_opaque.clear();
		self.kept.posed_transparent.clear();
		self.build_posed(world, shared, gpu, sight);
		self.kept.rank_groups();

		for index in 0..self.items.len() {
			let (node, group) = self.kept.posed_groups[index];
			let item = &self.items[index];
			self.kept.list_posed(
				group,
				item.view_mask,
				item.depth,
				node,
				index as u32 | POSED,
			);
		}

		self.kept.posed_opaque.sort_unstable();
		self.kept.posed_transparent.sort_unstable();
		self.kept.look(sight);
		merge_sorted(
			&self.kept.static_opaque,
			&self.kept.posed_opaque,
			&mut self.kept.opaque,
		);
		merge_sorted(
			&self.kept.static_transparent,
			&self.kept.posed_transparent,
			&mut self.kept.transparent,
		);

		if self.kept.soft_shadow > 0.0 {
			self.kept.rebuild_static_shadows();
			self.emit_kept_soft_shadows(sight);
		}

		self.trace_kept(sight);
		let listed = self.kept.opaque.len() + self.kept.transparent.len();
		let seen = listed - self.items.len();
		self.culled += (self.kept.shown - seen) as u32;
	}

	/// Emits soft ground-disc shadow records for static and posed models in `NodeId` order.
	fn emit_kept_soft_shadows(&mut self, sight: &Sight<'_>) {
		let opacity = self.kept.soft_shadow;
		let static_list = &self.kept.static_shadows;
		let posed_list = &self.kept.posed_shadows;
		let (mut si, mut pi) = (0, 0);

		while si < static_list.len() || pi < posed_list.len() {
			let (_, bounds, ground) = if pi >= posed_list.len()
				|| (si < static_list.len() && static_list[si].0 <= posed_list[pi].0)
			{
				let entry = static_list[si];
				si += 1;
				entry
			} else {
				let entry = posed_list[pi];
				pi += 1;
				entry
			};

			if let Some(record) = shadow_record(bounds, ground, opacity, sight) {
				self.shadow_records.push(record);
			}
		}
	}

	/// Works out the models that have a pose, storing each item's `(node, group)` in
	/// `self.kept.posed_groups` with zero heap allocations.
	fn build_posed(&mut self, world: &World, shared: &Shared, gpu: &Gpu, sight: &Sight<'_>) {
		let posed = std::mem::take(&mut self.kept.posed);
		let mut groups = std::mem::take(&mut self.kept.posed_groups);
		let mut shadows = std::mem::take(&mut self.kept.posed_shadows);
		groups.clear();
		shadows.clear();
		let soft_shadow = self.kept.soft_shadow > 0.0;

		for &id in &posed {
			let node = world.nodes.get(&id);
			let instance = node.and_then(|node| node.instance.as_ref());

			if let (Some(node), Some(instance)) = (node, instance)
				&& let (Some(asset), Some(pose)) = (&instance.asset, &instance.pose)
			{
				let bounds = self.build_model(
					shared, gpu, id, asset, instance, pose, world.time, sight, NONE, None,
				);

				if soft_shadow && instance.cast_shadow && !bounds.is_empty() {
					shadows.push((id, bounds, node.world.w_axis.y));
				}
			}

			for item in &self.items[groups.len()..] {
				let batch = Batch {
					variant: item.variant,
					asset: Arc::as_ptr(&self.kept.uses[item.asset].asset) as usize,
					material: item.material,
					first_index: item.first_index,
					base_vertex: (item.vertex_offset / size_of::<Vertex>() as u64) as u32,
					skin_base: item
						.skin_offset
						.map(|offset| (offset / size_of::<SkinVertex>() as u64) as u32),
					morphs: item.morphs,
				};
				let group = self
					.kept
					.group(NONE, batch, item.index_count, item.asset, false);
				groups.push((id, group));
			}
		}

		self.kept.posed_groups = groups;
		self.kept.posed_shadows = shadows;
		self.kept.posed = posed;
	}

	/// Turns what is in view into draws, and has the instances in `buffer` match.
	pub(super) fn batch_kept(&mut self, buffer: &mut Growable, gpu: &Gpu) {
		let count = self.kept.opaque.len() + self.kept.transparent.len();

		if buffer.reserve(gpu.device(), (count * RECORD) as u64) {
			self.kept.instances.clear();
		}

		let missing = self.draw_kept();

		if missing.is_empty() {
			return;
		}

		if self.kept.dirty_runs.len() <= 16 {
			for idx in 0..self.kept.dirty_runs.len() {
				let run = self.kept.dirty_runs[idx].clone();
				let records = self.kept_records(run.clone()).map(bytemuck::cast);
				send::<RECORD>(buffer, gpu, run.start, records);
			}
		} else {
			let records = self.kept_records(missing.clone()).map(bytemuck::cast);
			send::<RECORD>(buffer, gpu, missing.start, records);
		}
	}

	/// Turns what is in view into draws. Returns the instances to upload: from
	/// the first that is not on the GPU to the last.
	fn draw_kept(&mut self) -> Range<usize> {
		let items = std::mem::take(&mut self.items);
		let (opaque, transparent) = (
			std::mem::take(&mut self.kept.opaque),
			std::mem::take(&mut self.kept.transparent),
		);
		let mut instances = std::mem::take(&mut self.kept.instances);
		let mut dirty_runs = std::mem::take(&mut self.kept.dirty_runs);
		dirty_runs.clear();
		instances.resize(opaque.len() + transparent.len(), NONE);
		let mut missing = Missing::among(instances.len());
		// The group of the last draw, if one more of it can join.
		let mut open = None;

		for (at, key) in opaque.iter().chain(&transparent).enumerate() {
			let (index, instance) = (*key as u32, at as u32);
			let before = std::mem::replace(&mut instances[at], index);

			if index & POSED != 0 {
				missing.add_if(true, at);
				record_dirty_run(&mut dirty_runs, at);
				self.draw(&items[(index & !POSED) as usize], instance);
				open = None;
				continue;
			}

			let place = index as usize;
			let group = self.kept.tags[place].group;
			let view_mask = self.kept.seen_by[place];
			let outlined = self.kept.outlined[place];
			let changed = self.kept.changed_in[place] == self.kept.frames;

			if index != before || changed {
				missing.add_if(true, at);
				record_dirty_run(&mut dirty_runs, at);
			}

			if open == Some((group, view_mask))
				&& let Some(last) = self.draws.last_mut()
			{
				last.instances.end += 1;
				last.outlined |= outlined;
				continue;
			}

			let kind = &self.kept.groups[group as usize];
			let mut draw = kind.draw(instance, view_mask);
			draw.outlined = outlined;
			self.draws.push(draw);
			open = (!kind.batch.variant.blend).then_some((group, view_mask));
		}

		self.items = items;
		self.kept.opaque = opaque;
		self.kept.transparent = transparent;
		self.kept.instances = instances;
		self.kept.dirty_runs = dirty_runs;
		self.kept.frames = self.kept.frames.wrapping_add(1);
		missing.range()
	}

	/// What the GPU's `instances` are.
	fn kept_records(
		&self,
		instances: Range<usize>,
	) -> impl ExactSizeIterator<Item = InstanceRecord> {
		self.kept.instances[instances].iter().map(|index| {
			if index & POSED != 0 {
				return self.items[(index & !POSED) as usize].record;
			}

			self.kept.records[*index as usize]
		})
	}

	/// Instance record at GPU slot `index` (works for both kept and unkept frames).
	pub(super) fn instance_record_at(&self, index: usize) -> InstanceRecord {
		if self.keeps {
			let raw = self.kept.instances[index];

			if raw & POSED != 0 {
				self.items[(raw & !POSED) as usize].record
			} else {
				self.kept.records[raw as usize]
			}
		} else {
			self.records[index]
		}
	}
}

/// Merges two sorted `u128` slices into `out` in O(N + M) without allocating.
fn merge_sorted(a: &[u128], b: &[u128], out: &mut Vec<u128>) {
	out.clear();

	if b.is_empty() {
		out.extend_from_slice(a);
		return;
	}

	if a.is_empty() {
		out.extend_from_slice(b);
		return;
	}

	out.reserve(a.len() + b.len());
	let (mut i, mut j) = (0, 0);

	while i < a.len() && j < b.len() {
		if a[i] <= b[j] {
			out.push(a[i]);
			i += 1;
		} else {
			out.push(b[j]);
			j += 1;
		}
	}

	out.extend_from_slice(&a[i..]);
	out.extend_from_slice(&b[j..]);
}

/// Appends `index` to `runs`, coalescing runs separated by at most 8 instances.
fn record_dirty_run(runs: &mut Vec<Range<usize>>, index: usize) {
	if let Some(last) = runs.last_mut()
		&& index <= last.end + 8
	{
		last.end = index + 1;
		return;
	}

	runs.push(index..index + 1);
}

/// The instances to upload: from the first that is not on the GPU to the last.
struct Missing(Range<usize>);

impl Missing {
	/// None of `count` instances.
	fn among(count: usize) -> Self {
		Self(count..0)
	}

	fn add_if(&mut self, missing: bool, instance: usize) {
		if missing {
			self.0.start = self.0.start.min(instance);
			self.0.end = self.0.end.max(instance + 1);
		}
	}

	fn range(self) -> Range<usize> {
		if self.0.is_empty() { 0..0 } else { self.0 }
	}
}

/// Writes `records` of `SIZE` bytes into `buffer`, the first of them as number
/// `start`.
fn send<const SIZE: usize>(
	buffer: &Growable,
	gpu: &Gpu,
	start: usize,
	records: impl ExactSizeIterator<Item = [u8; SIZE]>,
) {
	if let Some(buffer) = &buffer.buffer
		&& let Some(size) = wgpu::BufferSize::new((records.len() * SIZE) as u64)
		&& let Some(mut upload) = gpu
			.queue()
			.write_buffer_with(buffer, (start * SIZE) as u64, size)
	{
		let (chunks, _) = upload.slice(..).into_chunks::<SIZE>();
		chunks.write_iter(records);
	}
}

impl Group {
	/// A draw of its part at `instance`, for the views in `view_mask`.
	fn draw(&self, instance: u32, view_mask: u8) -> Draw {
		let base_vertex = u64::from(self.batch.base_vertex);

		Draw {
			view_mask,
			variant: self.batch.variant,
			asset: self.slot,
			material: self.batch.material,
			first_index: self.batch.first_index,
			index_count: self.index_count,
			vertex_count: 0,
			vertex_offset: base_vertex * size_of::<Vertex>() as u64,
			ink_offset: base_vertex * size_of::<InkVertex>() as u64,
			skin_offset: None,
			outlined: false,
			knockout: None,
			stencil_ref: 0,
			morphs: MorphSource::None,
			instances: instance..instance + 1,
		}
	}
}

#[cfg(all(test, not(target_arch = "wasm32")))]
pub(super) mod tests {
	use glam::Quat;
	use glam::Vec3;

	use super::*;
	use crate::Asset;
	use crate::FrameStats;
	use crate::PartPose;
	use crate::ProceduralMaterial;
	use crate::asset::Ground;
	use crate::asset::Image;
	use crate::asset::NamedImage;
	use crate::casters::CasterList;
	use crate::casters::CasterRecord;
	use crate::dice::Dice;
	use crate::protocol::AntiAliasing;
	use crate::protocol::AssetId;
	use crate::protocol::Backdrop;
	use crate::protocol::Blend;
	use crate::protocol::Ink;
	use crate::protocol::Light;
	use crate::protocol::MaterialOverride;
	use crate::protocol::Op;
	use crate::protocol::Play;
	use crate::protocol::PostProcessConfig;
	use crate::protocol::PunctualLight;
	use crate::protocol::ShadowConfig;
	use crate::protocol::Style;
	use crate::protocol::Transform;
	use crate::renderer::RenderTarget;
	use crate::renderer::Renderer;
	use crate::renderer::Surroundings;
	use crate::renderer::fixture;

	const NODES: u32 = 40;

	/// How large the pictures are that are compared.
	const PICTURE: [u32; 2] = [48, 32];

	/// A GPU to draw with, if this machine has one.
	fn gpu() -> Option<Gpu> {
		match Gpu::headless() {
			Ok(gpu) => Some(gpu),
			Err(error) if error.is_unavailable() => None,
			Err(error) => panic!("{error}"),
		}
	}

	/// What a camera sees whose view is `view`, `angle` high.
	fn seen_from(view: Mat4, angle: f32) -> ViewParams {
		ViewParams {
			view,
			projection: glam::camera::rh::proj::directx::perspective(angle, 1.0, 0.1, 50.0),
			viewport: [0.0, 0.0, 64.0, 64.0],
		}
	}

	/// A box of wet earth.
	pub(in crate::renderer) fn mud() -> Asset {
		let texture = |name: &str| {
			let mut image = NamedImage::from(Image::from_pixels(1, 1, vec![128; 4]));
			name.clone_into(&mut image.name);
			image
		};
		let mut mud = Asset::box_mesh([1.0; 3], ProceduralMaterial::new());
		mud.grounds.push(Ground {
			mask: texture("mask"),
			colors: vec![texture("colour")],
			normals: vec![texture("normal")],
			surfaces: vec![texture("surface")],
			corner: [0.0; 2],
			side: 1.0,
			normal_scale: 1.0,
			strength: [1.0; 2],
			wet_roughness: 0.25,
			wet_color: [0.7; 3],
		});
		mud.materials[0].ground = Some(0);
		mud
	}

	/// Models with one part and with several, seen through and not, with a skin
	/// and without.
	fn models() -> Vec<Arc<Asset>> {
		let plain = ProceduralMaterial::new;
		let loaded = [
			fixture::multi_material_parts(),
			fixture::blended_textured_quad(),
			fixture::rig(),
		];
		let mut models = vec![
			Asset::box_mesh([1.0; 3], plain()),
			Asset::box_mesh([0.5; 3], plain()),
			Asset::box_mesh([2.0; 3], plain()),
			Asset::sphere(0.5, 8, 6, plain().double_sided(true)),
			Asset::sphere(0.5, 8, 6, plain().alpha_blend()),
			Asset::box_mesh([1.5; 3], plain().alpha_mask(0.5)),
			mud(),
		];
		models.extend(loaded.map(|bytes| Asset::from_slice(&bytes).unwrap()));
		models.into_iter().map(Arc::new).collect()
	}

	/// What a game or a guest may do to a scene that draws `models`.
	fn op(dice: &mut Dice, models: u32) -> Op {
		let node = NodeId(dice.roll(NODES));

		match dice.roll(19) {
			0..6 => Op::Spawn {
				node,
				asset: Some(AssetId(dice.roll(models))),
				parent: (dice.roll(4) == 0).then(|| NodeId(dice.roll(NODES))),
			},
			6 => Op::Remove { node },
			7..12 => Op::SetTransform {
				node,
				transform: Transform {
					// On a grid, so that many are equally deep.
					translation: [
						dice.roll(9) as f32 - 4.0,
						dice.roll(3) as f32 - 1.0,
						dice.roll(12) as f32 - 9.0,
					],
					rotation: Quat::from_rotation_y(dice.roll(4) as f32).to_array(),
					// One in four is a mirror image.
					scale: [if dice.roll(4) == 0 { -1.0 } else { 1.0 }, 1.0, 1.0],
				},
			},
			12 => Op::SetVisible {
				node,
				visible: dice.roll(3) > 0,
			},
			13 => Op::SetPartVisible {
				node,
				part: ["head", "left"][dice.roll(2) as usize].to_owned(),
				visible: dice.roll(2) > 0,
			},
			14 => Op::SetMaterial {
				node,
				part: None,
				material: MaterialOverride {
					color: Some([1.0, 0.0, 0.0, 1.0]),
					opacity: Some(dice.roll(3) as f32 * 0.5),
					..MaterialOverride::default()
				},
			},
			15 if dice.roll(2) == 0 => Op::SetWetness {
				node,
				part: None,
				wetness: dice.roll(3) as f32 * 0.5,
			},
			15 => Op::SetBlend {
				node,
				part: None,
				blend: [Blend::Normal, Blend::Additive][dice.roll(2) as usize],
			},
			16 => Op::Play {
				node,
				play: Play::new(["raise", "nod", "swell"][dice.roll(3) as usize]),
			},
			17 => Op::SetShadow {
				node,
				cast: dice.roll(2) > 0,
			},
			_ => Op::SetCamera {
				transform: Transform {
					translation: [dice.roll(3) as f32 - 1.0, 0.0, dice.roll(5) as f32],
					rotation: Quat::from_rotation_y(dice.roll(3) as f32 * 0.4 - 0.4).to_array(),
					..Transform::IDENTITY
				},
				fov_y: 0.8,
				near: 0.1,
				far: 12.0,
			},
		}
	}

	fn renderer(gpu: &Gpu, models: &[Arc<Asset>]) -> Renderer {
		let mut renderer = Renderer::new(gpu);
		let world = renderer.world_mut();
		world.apply([Op::SetLight(Light {
			shadow: 0.0,
			..Light::default()
		})]);

		for (id, model) in models.iter().enumerate() {
			let asset = AssetId(id as u32);
			world.apply([Op::LoadAsset {
				asset,
				path: "model.glb".to_owned(),
			}]);
			world.asset_loaded(asset, Ok(Arc::clone(model)));
		}

		renderer
	}

	fn records(scratch: &FrameScratch, instances: Range<usize>) -> Vec<InstanceRecord> {
		if scratch.keeps {
			scratch.kept_records(instances).collect()
		} else {
			scratch.records[instances].to_vec()
		}
	}

	/// Where a texel of the frame's data is behind the plots, which come in no
	/// certain order.
	fn behind_plots(scratch: &FrameScratch, texel: u32) -> u32 {
		let plots = scratch.plots.texels().len() as u32;
		if texel == NONE { NONE } else { texel - plots }
	}

	/// `record`, and the plot that it says it stands on.
	fn with_plot(
		scratch: &FrameScratch,
		mut record: InstanceRecord,
		skinned: bool,
	) -> (InstanceRecord, Option<[[f32; 4]; 2]>) {
		let [first, morph, ..] = &mut record.params;
		*morph = behind_plots(scratch, *morph);

		if skinned || *first == NONE {
			*first = behind_plots(scratch, *first);
			return (record, None);
		}

		let at = std::mem::take(first) as usize;
		(record, Some([scratch.texels[at], scratch.texels[at + 1]]))
	}

	/// All that decides what a frame looks like, in the order it is drawn.
	fn drawn(renderer: &Renderer) -> Vec<String> {
		let scratch = &renderer.scratch;
		let draws = scratch.draws.iter().map(|draw| {
			let range = draw.instances.start as usize..draw.instances.end as usize;
			let records: Vec<_> = records(scratch, range)
				.into_iter()
				.map(|record| with_plot(scratch, record, draw.variant.skinned))
				.collect();

			format!(
				"{:b} {:?} {:p} {} {}+{} {} {} {:?} {:?} {} {:?} {records:?}",
				draw.view_mask,
				draw.variant,
				Arc::as_ptr(&scratch.assets[draw.asset]),
				draw.material,
				draw.first_index,
				draw.index_count,
				draw.vertex_offset,
				draw.ink_offset,
				draw.skin_offset,
				draw.morphs,
				draw.outlined,
				draw.instances,
			)
		});
		// Rows are filled up with zeros when they are uploaded.
		let texels = scratch.texels.iter().rposition(|texel| *texel != [0.0; 4]);
		let texels = texels.map_or(&[][..], |last| {
			scratch.texels[..=last]
				.get(1 + scratch.plots.texels().len()..)
				.unwrap_or_default()
		});
		let [new, kept] = scratch.caster_lists();
		let kept_record = |at: usize| {
			let place = scratch.kept.casting.instances[at];
			scratch.kept.caster_record(place)
		};
		// In a shadow map, the order of draws and of instances changes nothing.
		let mut casters = described(scratch, new, |at| new.records()[at]);
		casters.extend(described(scratch, kept, kept_record));
		casters.sort_unstable();

		draws
			.chain([format!("{texels:?}")])
			.chain(casters)
			.collect()
	}

	/// The draws of `list`, where `record` gives each of its instances.
	fn described(
		scratch: &FrameScratch,
		list: &CasterList,
		record: impl Fn(usize) -> CasterRecord,
	) -> Vec<String> {
		list.drawn()
			.map(|(map, caster, instances)| {
				let mut records: Vec<String> = instances
					.map(|at| record(at).recounted(|texel| behind_plots(scratch, texel)))
					.map(|record| format!("{record:?}"))
					.collect();
				records.sort_unstable();
				format!(
					"map {map}: {:p} {:?} {}+{} {} {:?} {records:?}",
					Arc::as_ptr(&scratch.assets[caster.asset]),
					caster.cutout,
					caster.first_index,
					caster.index_count,
					caster.vertex_offset,
					caster.skin_offset,
				)
			})
			.collect()
	}

	/// The sun and a lamp somewhere else, and shadow maps for them or none.
	fn relight(dice: &mut Dice) -> [Op; 3] {
		let mut aside = || dice.roll(5) as f32 - 2.0;
		let direction = [aside(), -2.0, aside()];
		let lamp = [aside(), 6.0, aside()];
		let light = Light {
			direction,
			..Light::default()
		};
		let spot = PunctualLight::spot(lamp, [0.1, -1.0, 0.0], [1.0; 3], 50.0, 12.0, 0.3, 0.6);
		let spot = PunctualLight {
			casts_shadow: dice.roll(2) == 0,
			..spot
		};
		[
			Op::SetLight(light),
			Op::SetPunctualLights(vec![spot]),
			Op::SetShadows(ShadowConfig {
				enabled: dice.roll(4) > 0,
				cascades: 1 + dice.roll(3) as u8,
				resolution: 256,
				max_distance: 20.0,
				// Under a wide sun a coarse map also holds what only shades the
				// nearer ones, which is a second volume.
				sun_width: [0.0, 0.53, 10.0][dice.roll(3) as usize],
				..ShadowConfig::default()
			}),
		]
	}

	/// `renderer`'s scene for two views at once, `angles` wide, as water asks for.
	fn drawn_for_two(renderer: &mut Renderer, angles: [f32; 2]) -> Vec<String> {
		let back = Mat4::from_translation(Vec3::Z * -9.0);
		let views = [(0.4, angles[0]), (-0.4, angles[1])]
			.map(|(turn, angle)| seen_from(back * Mat4::from_rotation_y(turn), angle));
		renderer.shadow_config = renderer.world.settings.shadows;
		renderer.plan_shadows(&views);
		let (scratch, world) = (&mut renderer.scratch, &mut renderer.world);
		let casts = &renderer.shadow_plan.volumes;

		if scratch.build(
			world,
			&renderer.shared,
			&renderer.gpu,
			&views,
			casts,
			None,
			0.0,
		) {
			let maps = renderer.shadow_plan.maps();
			scratch.batch(&mut renderer.instances, maps, &renderer.gpu);
		}

		drawn(renderer)
	}

	/// What a host does by hand to the model at a node: takes it to one side,
	/// gives its face another shape, or lets go of either.
	fn hold(world: &mut World, held: Option<(NodeId, u32)>) {
		match held {
			Some((node, 0)) => world.release_model(node),
			Some((node, 1)) => world.release_shapes(node),
			Some((node, 2)) => {
				world.shape_model(node, [(0, 0.6)]);
			}
			Some((node, aside)) => {
				let part = PartPose {
					translation: Vec3::X * (aside - 2) as f32,
					rotation: Quat::IDENTITY,
					scale: Vec3::ONE,
				};
				world.pose_model(node, [(1, part)]);
			}
			None => {}
		}
	}

	/// Two renderers of the same scene, one of which keeps nothing and does all of
	/// every frame, as all of them did before there was anything to keep.
	struct Twins {
		keeps: Renderer,
		forgets: Renderer,
	}

	impl Twins {
		fn new(gpu: &Gpu, models: &[Arc<Asset>]) -> Self {
			let mut forgets = renderer(gpu, models);
			forgets.scratch.keeps_nothing = true;
			forgets.spares_nothing = true;

			Self {
				keeps: renderer(gpu, models),
				forgets,
			}
		}

		fn advance(&mut self, ops: &[Op], held: Option<(NodeId, u32)>) {
			for renderer in [&mut self.keeps, &mut self.forgets] {
				renderer.world_mut().apply(ops.iter().cloned());
				hold(renderer.world_mut(), held);
				renderer.advance(0.02);
			}
		}

		/// Has both draw the scene once for something that is not its next frame.
		fn capture(&mut self) {
			let around = Surroundings::new(Vec3::ZERO, 5.0);

			for renderer in [&mut self.keeps, &mut self.forgets] {
				renderer.capture_surroundings(&around, |_, _| true).unwrap();
			}
		}

		/// Has both draw a picture. `moment` says when, should they differ.
		fn assert_same_picture(&mut self, moment: &str) {
			let [width, height] = PICTURE;
			let [ours, theirs] = [&mut self.keeps, &mut self.forgets]
				.map(|renderer| renderer.render_to_rgba(width, height).unwrap());
			assert_eq!(drawn(&self.keeps), drawn(&self.forgets), "{moment}");
			let but_for_maps = |renderer: &Renderer| FrameStats {
				shadow_maps: 0,
				..renderer.stats
			};
			assert_eq!(
				but_for_maps(&self.keeps),
				but_for_maps(&self.forgets),
				"{moment}"
			);
			assert!(ours == theirs, "{moment}: the pictures differ");
			assert!(!self.forgets.scratch.keeps);
		}

		/// Has both draw two views at once, and adds which views saw a draw to
		/// `masks`.
		fn assert_same_for_two(&mut self, moment: &str, masks: &mut BTreeSet<u8>) {
			// Much of what the wide one holds whole is on the edge of the other.
			for angles in [[2.6, 0.6], [2.6, 0.6], [0.6, 2.6]] {
				let ours = drawn_for_two(&mut self.keeps, angles);
				let theirs = drawn_for_two(&mut self.forgets, angles);
				assert_eq!(ours, theirs, "{moment}, two views");
				let draws = self.keeps.scratch.draws.iter();
				masks.extend(draws.map(|draw| draw.view_mask));
			}
		}
	}

	/// The frames of a trial that are drawn in ink, in which nothing is kept.
	const INKED: Range<u32> = 30..34;

	/// What happens to a scene from the frame before to `frame`. `lights` says
	/// whether its lights change too.
	fn happenings(dice: &mut Dice, frame: u32, models: u32, lights: bool) -> Vec<Op> {
		// Now and then nothing happens for two frames.
		let most = if frame % 10 > 7 { 1 } else { 8 };
		let mut ops: Vec<Op> = (0..dice.roll(most)).map(|_| op(dice, models)).collect();

		if [INKED.start, INKED.end].contains(&frame) {
			ops.push(Op::SetStyle(Style {
				ink: INKED.contains(&frame).then(Ink::default),
				..Style::default()
			}));
		}

		if lights && dice.roll(6) == 0 {
			ops.extend(relight(dice));
		}

		ops
	}

	/// Whether `ops` leave the light with the soft shadows that are not kept, if
	/// they say.
	fn softens(ops: &[Op]) -> Option<bool> {
		ops.iter().rev().find_map(|op| match op {
			Op::SetShadows(config) => Some(!config.enabled),
			_ => None,
		})
	}

	/// How much a comparison has seen of what it is there to compare.
	#[derive(Debug, Default)]
	struct Tally {
		still: u32,
		culled: u32,
		most: u32,
		shadows: u32,
		masks: BTreeSet<u8>,
	}

	fn compare_a_scene(seed: u64, gpu: &Gpu, models: &[Arc<Asset>], tally: &mut Tally) {
		let mut dice = Dice::new(seed);
		let mut twins = Twins::new(gpu, models);
		let mut soft = false;

		for frame in 0..60 {
			let moment = format!("seed {seed}, frame {frame}");
			let ops = happenings(&mut dice, frame, models.len() as u32, seed % 2 == 1);
			soft = softens(&ops).unwrap_or(soft);

			// The scene goes to a renderer that has never seen it.
			if frame == 45 {
				twins.keeps = Renderer::with_world(gpu, twins.keeps.into_world());
			}

			// A host may pose or shape a model itself, in a call and not an op.
			let held = (dice.roll(6) == 0).then(|| (NodeId(dice.roll(NODES)), dice.roll(5)));
			let last = drawn(&twins.keeps);
			twins.advance(&ops, held);

			if frame % 7 == 0 && gpu.capabilities().supports_hdr_rgba16f_render {
				twins.capture();
			}

			if frame % 3 == 0 {
				twins.assert_same_for_two(&moment, &mut tally.masks);
			}

			twins.assert_same_picture(&moment);
			let keeps = &twins.keeps;
			assert!(keeps.scratch.keeps);
			tally.still += u32::from(last == drawn(keeps));
			tally.culled += keeps.stats.culled;
			tally.most = tally.most.max(keeps.stats.instances);
			tally.shadows += keeps.stats.shadow_draws;
		}
	}

	#[test]
	fn what_is_kept_draws_as_what_is_worked_out_again() {
		let Some(gpu) = gpu() else { return };
		let models = models();
		let mut tally = Tally::default();

		for seed in 0..6 {
			compare_a_scene(seed, &gpu, &models, &mut tally);
		}

		assert!(
			tally.still > 10 && tally.culled > 500 && tally.most > 30 && tally.shadows > 500,
			"{tally:?}"
		);
		assert!(
			[1, 2, 3].iter().all(|mask| tally.masks.contains(mask)),
			"{tally:?}"
		);
	}

	/// Every part that moved by itself in the last frame, or came to rest in it.
	/// Without `posed`, those with joints or morph targets are left out.
	fn moved(renderer: &Renderer, posed: bool) -> Vec<String> {
		let moved = &renderer.scratch.moved;
		let mut parts = Vec::new();

		for draw in &moved.draws {
			let model = Arc::as_ptr(&renderer.scratch.assets[draw.asset]);

			for instance in draw.instances.clone() {
				let record = &moved.records[instance as usize];
				let is_posed = record.params != [NONE; 4];

				if record.marks != 0 && (posed || !is_posed) {
					let part = (model, draw.first_index, draw.variant, is_posed);
					let motion = (record.model, record.last, record.marks);
					parts.push(format!("{part:?} {motion:?}"));
				}
			}
		}

		parts.sort_unstable();
		parts
	}

	#[test]
	fn what_is_kept_moves_as_what_is_worked_out_again() {
		let Some(gpu) = gpu() else { return };
		let caps = gpu.capabilities();

		if !(caps.is_modern() && caps.supports_compute && caps.supports_hdr_rgba16f_render) {
			return;
		}

		let models = models();
		let mut seen = 0;

		for seed in 0..6 {
			let mut dice = Dice::new(seed);
			let mut twins = Twins::new(&gpu, &models);
			let post = PostProcessConfig {
				hdr: true,
				anti_aliasing: AntiAliasing::OverTime,
				..PostProcessConfig::default()
			};
			// All of it is in view, and nothing is seen through: a part that wasn't
			// drawn, or not in this pass, left nothing in the last picture.
			let start = [
				Op::SetPostProcess(post),
				Op::SetBackdrop(Backdrop::Color([0.0, 0.0, 0.0, 1.0])),
				Op::SetCamera {
					transform: Transform::from_translation(0.0, 0.0, 60.0),
					fov_y: 1.6,
					near: 0.1,
					far: 200.0,
				},
			];
			twins.advance(&start, None);

			for frame in 0..60 {
				let ops = happenings(&mut dice, frame, models.len() as u32, false);
				let is_other = |op: &Op| {
					matches!(
						op,
						Op::SetStyle(_) | Op::SetCamera { .. } | Op::SetMaterial { .. }
					)
				};
				let ops: Vec<Op> = ops.into_iter().filter(|op| !is_other(op)).collect();
				let held = (dice.roll(6) == 0).then(|| (NodeId(dice.roll(NODES)), dice.roll(5)));
				twins.advance(&ops, held);
				let [ours, theirs] = [&mut twins.keeps, &mut twins.forgets].map(|renderer| {
					let texture = renderer.offscreen(PICTURE[0], PICTURE[1]).unwrap();
					let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
					let format = wgpu::TextureFormat::Rgba8Unorm;
					let target = RenderTarget::new(&view, format, PICTURE[0], PICTURE[1]);
					renderer.render(&target).unwrap();
					&*renderer
				});
				// What has a pose rests in a frame that is not worked out again.
				let posed = ours.scratch.moved.is_new;
				let [ours, theirs] = [ours, theirs].map(|renderer| moved(renderer, posed));
				assert_eq!(ours, theirs, "seed {seed}, frame {frame}");
				seen += ours.len();
			}
		}

		assert!(seen > 400, "{seen}");
	}

	#[test]
	fn a_scene_that_stands_still_is_not_worked_out_again() {
		let Some(gpu) = gpu() else { return };
		let model = Arc::new(Asset::box_mesh([1.0; 3], ProceduralMaterial::new()));
		let mut renderer = renderer(&gpu, &[model]);
		let spawn = |node| Op::Spawn {
			node: NodeId(node),
			asset: Some(AssetId(0)),
			parent: None,
		};
		let place = |node, x| Op::SetTransform {
			node: NodeId(node),
			transform: Transform::from_translation(x, 0.0, 0.0),
		};
		renderer
			.world_mut()
			.apply((0..100).flat_map(|node| [spawn(node), place(node, node as f32)]));
		let frame = |renderer: &mut Renderer, ops: Vec<Op>| {
			renderer.world_mut().apply(ops);
			renderer.advance(0.01);
			let views = [seen_from(Mat4::from_translation(Vec3::Z * -3.0), 0.8)];
			let (scratch, world) = (&mut renderer.scratch, &mut renderer.world);
			let casts = CasterVolumes::default();
			scratch
				.build(
					world,
					&renderer.shared,
					&renderer.gpu,
					&views,
					&casts,
					None,
					0.0,
				)
				.then(|| scratch.draw_kept())
		};
		assert_eq!(frame(&mut renderer, vec![]), Some(0..2), "all in view");
		assert_eq!(frame(&mut renderer, vec![]), None);
		assert_eq!(renderer.scratch.kept.shown, 100);

		assert_eq!(frame(&mut renderer, vec![place(1, 0.5)]), Some(1..2));
		assert_eq!(renderer.scratch.kept.changed, [NodeId(1)]);
		assert_eq!(frame(&mut renderer, vec![]), None);
		let far = frame(&mut renderer, vec![place(4, 50.0)]);
		assert!(
			far.is_some_and(|missing| missing.is_empty()),
			"it is out of view"
		);

		// What is gone leaves its place to what comes next, and its asset goes
		// with the last one.
		let remove = |node| Op::Remove { node: NodeId(node) };
		assert!(frame(&mut renderer, vec![remove(4), remove(5)]).is_some());
		assert_eq!(renderer.scratch.kept.shown, 98);
		assert!(frame(&mut renderer, vec![spawn(200), spawn(201)]).is_some());
		assert_eq!(renderer.scratch.kept.tags.len(), 100);
		assert_eq!(renderer.scratch.assets.len(), 1);
		assert!(frame(&mut renderer, (0..202).map(remove).collect()).is_some());
		assert_eq!(renderer.scratch.kept.shown, 0);
		assert!(renderer.scratch.assets.is_empty());
		assert!(renderer.scratch.kept.group_index.is_empty());
	}

	/// A buffer that is too small is replaced, and the new one has nothing in it.
	#[test]
	fn what_is_kept_is_sent_again_when_its_buffer_grows() {
		let Some(gpu) = gpu() else { return };
		let models = [Arc::new(Asset::box_mesh(
			[1.0; 3],
			ProceduralMaterial::new(),
		))];
		let spawn = |node, translation, scale| {
			let transform = Transform {
				translation,
				scale,
				..Transform::IDENTITY
			};
			let node = NodeId(node);
			[
				Op::Spawn {
					node,
					asset: Some(AssetId(0)),
					parent: None,
				},
				Op::SetTransform { node, transform },
			]
		};
		let mut twins = Twins::new(&gpu, &models);
		let mut frame = |ops: Vec<Op>| {
			twins.advance(&ops, None);
			twins.assert_same_picture("after a change");
			let Renderer {
				instances, scratch, ..
			} = &twins.keeps;
			[instances, &scratch.kept.casting.list.instances]
				.map(|growable| growable.buffer.as_ref().unwrap().size())
		};
		let mut ops = vec![
			Op::SetLight(Light {
				direction: [-1.0, -1.0, 0.0],
				..Light::default()
			}),
			Op::SetShadows(ShadowConfig {
				enabled: true,
				cascades: 1,
				resolution: 256,
				..ShadowConfig::default()
			}),
			Op::SetCamera {
				transform: Transform::from_translation(0.0, 1.0, 6.0),
				fov_y: 0.8,
				near: 0.1,
				far: 50.0,
			},
		];
		ops.extend(spawn(0, [0.0, -1.0, 0.0], [20.0, 0.2, 20.0]));
		ops.extend(spawn(1, [1.0, 1.0, 0.0], [1.0; 3]));
		let before = frame(ops);
		let far = (2..5_000).flat_map(|node| spawn(node, [0.0, 0.0, -30.0], [1.0; 3]));
		let after = frame(far.collect());
		assert!(
			before[0] < after[0] && before[1] < after[1],
			"{before:?} {after:?}"
		);
	}

	#[test]
	fn depths_order_as_numbers_do() {
		let depths = [
			f32::NEG_INFINITY,
			-3.0,
			-0.5,
			-f32::MIN_POSITIVE,
			-0.0,
			0.0,
			0.25,
			7.0,
			f32::INFINITY,
			f32::NAN,
		];

		for pair in depths.windows(2) {
			assert!(pair[0].total_cmp(&pair[1]).is_lt());
			assert!(in_order(pair[0]) < in_order(pair[1]), "{pair:?}");
		}
	}
}
