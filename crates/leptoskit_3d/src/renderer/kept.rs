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
use crate::asset::Aabb;
use crate::asset::Asset;
use crate::asset::InkVertex;
use crate::asset::Primitive;
use crate::asset::Vertex;
use crate::casters::CasterVolumes;
use crate::casters::Mark;
use crate::casters::Within;
use crate::changes::NodeMap;
use crate::changes::Viewer;
use crate::gpu::Gpu;
use crate::gpu::MeshClass;
use crate::gpu::Shared;
use crate::gpu::Variant;
use crate::morph_sums::MorphSource;
use crate::protocol::NodeId;
use crate::upload::GpuMaterial;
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

	/// What the frame draws, in order. Each number is, from its highest bits, a
	/// group's rank, the depth, the node, and the part.
	opaque: Vec<u128>,
	/// The same from the depth on, farthest first.
	transparent: Vec<u128>,
	/// The views of the last frame, and its shadow maps.
	views: Vec<[Mat4; 2]>,
	casts: CasterVolumes,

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
}

struct Group {
	batch: Batch,
	index_count: u32,
	/// Where the asset is in [`FrameScratch::assets`].
	slot: usize,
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
}

impl Tag {
	const EMPTY: Self = Self {
		group: NONE,
		node: NodeId(0),
		casts: false,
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
	/// [`GpuAsset::id`](crate::upload::GpuAsset::id) there.
	asset_id: u64,
	/// The asset's materials there.
	materials: &'a [GpuMaterial],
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

	/// Whether a frame of `views`, with shadow maps around `casts`, would come out
	/// as the last one did.
	fn is_still(&mut self, views: &[ViewParams], casts: &CasterVolumes) -> bool {
		let views = views.iter().map(|view| [view.view, view.projection]);

		if self.changed.is_empty()
			&& views.clone().eq(self.views.iter().copied())
			&& self.casts == *casts
		{
			return true;
		}

		self.casts.copy_from(casts);
		self.views.clear();
		self.views.extend(views);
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

	/// Works out a part that is shown, and puts it in its place.
	fn write_part(&mut self, place: usize, limb: &Limb<'_>, primitive: &Primitive) {
		let world = limb.instance.world[limb.index];
		let overrides = &limb.instance.overrides[limb.index];
		let material = &limb.asset.materials[primitive.material];
		let blend = is_blended(material, overrides);
		let batch = Batch {
			variant: Variant {
				class: MeshClass::of(material, &limb.materials[primitive.material]),
				skinned: false,
				blend,
				double_sided: material.double_sided,
				mirrored: world.determinant() < 0.0,
				covers_samples: false,
				probes: false,
			},
			asset: Arc::as_ptr(limb.asset) as usize,
			material: primitive.material,
			first_index: primitive.first_index,
			base_vertex: primitive.base_vertex,
		};
		let last = self.tags[place].group;
		let tag = Tag {
			group: self.group(last, batch, primitive.index_count, limb.slot),
			node: limb.id,
			casts: limb.instance.cast_shadow && !blend,
		};
		self.put(place, tag, primitive.bounds.transformed(&world));
		self.records[place] =
			instance_record(overrides, material, world, [limb.plot, NONE], [0.0; 4], 0.0);
		self.mark_part(place, limb.asset_id);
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
	fn group(&mut self, last: u32, batch: Batch, index_count: u32, slot: usize) -> u32 {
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
			)
		});

		for (rank, index) in order.into_iter().enumerate() {
			self.groups[index as usize].rank = rank as u32;
		}

		self.sort_casters();
	}

	/// Lists what of the parts `sight` sees, and what casts a shadow in it.
	fn look(&mut self, sight: &Sight<'_>) {
		self.update_blocks();
		self.casting.parts.clear();

		for index in 0..self.blocks.len() {
			let (views, maps) = self.blocks[index].within(sight);
			let start = index * BLOCK;
			let places = start..(start + BLOCK).min(self.tags.len());

			if maps != (0, 0) {
				self.find_casters(sight.casts, places.clone(), maps);
			}

			if views != (0, 0) {
				self.find_seen(sight, places, views);
			}
		}
	}

	/// Lists which of the parts in `places` are in view. All of them are in the
	/// views in `wholly`, and some may be in those in `partly`.
	fn find_seen(&mut self, sight: &Sight<'_>, places: Range<usize>, (wholly, partly): (u8, u8)) {
		for place in places {
			let (tag, bounds) = (self.tags[place], &self.bounds[place]);

			if tag.group == NONE {
				continue;
			}

			let views = wholly | sight.seen_by(partly, bounds);

			if views == 0 {
				continue;
			}

			self.seen_by[place] = views;
			let depth = sight.depth(bounds);
			self.list(tag.group, depth, tag.node, place as u32);
		}
	}

	/// Lists something of `group` that is in view: a part, or a [`POSED`] item.
	fn list(&mut self, group: u32, depth: f32, node: NodeId, index: u32) {
		let group = &self.groups[group as usize];
		let depth = in_order(depth);

		if group.batch.variant.blend {
			self.transparent.push(key(0, !depth, node, index));
		} else {
			self.opaque.push(key(group.rank, depth, node, index));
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

			let maps = wholly | casts.holding_of(partly, &self.bounds[place]);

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
	) -> bool {
		let mut changed = std::mem::take(&mut self.kept.changed);

		if !world.take_redraws(&mut self.kept.viewer, &mut changed) {
			self.kept = Kept {
				viewer: std::mem::take(&mut self.kept.viewer),
				..Kept::default()
			};
			self.assets.clear();
			self.asset_index.clear();
			self.plots.clear();
			changed.extend(world.nodes.keys());
			changed.sort_unstable();
			// Not even an empty scene is one that was drawn before.
			self.kept.views.push([Mat4::NAN; 2]);
		}

		for &id in &changed {
			let shown = world.nodes.get(&id).filter(|node| !node.hidden);
			let model = shown.and_then(|node| {
				let instance = node.instance.as_ref()?;
				Some((instance, instance.asset.as_ref()?))
			});

			match model {
				Some((instance, asset)) => self.keep(shared, gpu, id, instance, asset),
				None => self.drop_model(id),
			}
		}

		self.kept.changed = changed;
		!self.kept.is_still(views, casts)
	}

	/// Works out the model at `id`.
	fn keep(
		&mut self,
		shared: &Shared,
		gpu: &Gpu,
		id: NodeId,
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
				self.write_parts(id, instance, asset, start);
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
		let start = if used.posed {
			self.kept.posed.insert(id);
			0
		} else {
			let parts = used.parts;
			let start = self.kept.reserve(parts);
			self.write_parts(id, instance, asset, start);
			start
		};

		self.kept.models.insert(
			id,
			Model {
				asset: address,
				start,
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

	/// Writes the parts of a model without a pose in the places from `start`.
	fn write_parts(&mut self, id: NodeId, instance: &Instance, asset: &Arc<Asset>, start: usize) {
		let slot = self.asset_index[&(Arc::as_ptr(asset) as usize)];
		let plot = self.plots.of(id);
		let mut places = start..;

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
				asset_id: self.assets[slot].id,
				materials: &self.assets[slot].materials,
				index,
				plot,
			};

			for (primitive, place) in asset.meshes[mesh].primitives.iter().zip(&mut places) {
				let last = self.kept.record_of(place).copied();

				if hidden {
					self.kept.put(place, Tag::EMPTY, Aabb::EMPTY);
				} else {
					self.kept.write_part(place, &limb, primitive);
				}

				let now = self.kept.record_of(place);

				if let Some(was) = instance.was.as_ref().filter(|_| last.is_none()) {
					self.moved.note_turned(place, &was[index], now);
				} else {
					self.moved.note(place, last.as_ref(), now);
				}
			}
		}
	}

	/// Finds what `sight` sees, and orders it.
	pub(super) fn build_kept(
		&mut self,
		world: &World,
		shared: &Shared,
		gpu: &Gpu,
		sight: &Sight<'_>,
	) {
		self.kept.opaque.clear();
		self.kept.transparent.clear();
		let groups = self.build_posed(world, shared, gpu, sight);
		self.kept.rank_groups();

		for (index, ((node, group), item)) in (0..).zip(groups.into_iter().zip(&self.items)) {
			self.kept.list(group, item.depth, node, index | POSED);
		}

		self.kept.look(sight);
		self.trace_kept(sight);
		let listed = self.kept.opaque.len() + self.kept.transparent.len();
		let seen = listed - self.items.len();
		self.culled += (self.kept.shown - seen) as u32;
		self.kept.opaque.sort_unstable();
		self.kept.transparent.sort_unstable();
	}

	/// Works out the models that have a pose. Returns the node and the group of
	/// each of their items.
	fn build_posed(
		&mut self,
		world: &World,
		shared: &Shared,
		gpu: &Gpu,
		sight: &Sight<'_>,
	) -> Vec<(NodeId, u32)> {
		let posed = std::mem::take(&mut self.kept.posed);
		let mut groups = Vec::new();

		for &id in &posed {
			let instance = world.nodes.get(&id).and_then(|node| node.instance.as_ref());

			if let Some(instance) = instance
				&& let (Some(asset), Some(pose)) = (&instance.asset, &instance.pose)
			{
				self.build_model(
					shared, gpu, id, asset, instance, pose, world.time, sight, NONE, None,
				);
			}

			for item in &self.items[groups.len()..] {
				let batch = Batch {
					variant: item.variant,
					asset: Arc::as_ptr(&self.kept.uses[item.asset].asset) as usize,
					material: item.material,
					first_index: item.first_index,
					base_vertex: (item.vertex_offset / size_of::<Vertex>() as u64) as u32,
				};
				let group = self.kept.group(NONE, batch, item.index_count, item.asset);
				groups.push((id, group));
			}
		}

		self.kept.posed = posed;
		groups
	}

	/// Turns what is in view into draws, and has the instances in `buffer` match.
	pub(super) fn batch_kept(&mut self, buffer: &mut Growable, gpu: &Gpu) {
		let count = self.kept.opaque.len() + self.kept.transparent.len();

		if buffer.reserve(gpu.device(), (count * RECORD) as u64) {
			self.kept.instances.clear();
		}

		let missing = self.draw_kept();
		let records = self.kept_records(missing.clone()).map(bytemuck::cast);
		send::<RECORD>(buffer, gpu, missing.start, records);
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
		instances.resize(opaque.len() + transparent.len(), NONE);
		let mut missing = Missing::among(instances.len());
		// The group of the last draw, if one more of it can join.
		let mut open = None;

		for (at, key) in opaque.iter().chain(&transparent).enumerate() {
			let (index, instance) = (*key as u32, at as u32);
			let before = std::mem::replace(&mut instances[at], index);

			if index & POSED != 0 {
				missing.add_if(true, at);
				self.draw(&items[(index & !POSED) as usize], instance);
				open = None;
				continue;
			}

			let place = index as usize;
			let group = self.kept.tags[place].group;
			let view_mask = self.kept.seen_by[place];
			let changed = self.kept.changed_in[place] == self.kept.frames;
			missing.add_if(index != before || changed, at);

			if open == Some(group)
				&& let Some(last) = self.draws.last_mut()
			{
				last.instances.end += 1;
				last.view_mask |= view_mask;
				continue;
			}

			let kind = &self.kept.groups[group as usize];
			self.draws.push(kind.draw(instance, view_mask));
			open = (!kind.batch.variant.blend).then_some(group);
		}

		self.items = items;
		self.kept.opaque = opaque;
		self.kept.transparent = transparent;
		self.kept.instances = instances;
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

		if scratch.build(world, &renderer.shared, &renderer.gpu, &views, casts, None) {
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
			assert_eq!(keeps.scratch.keeps, !INKED.contains(&frame) && !soft);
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
				.build(world, &renderer.shared, &renderer.gpu, &views, &casts, None)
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
