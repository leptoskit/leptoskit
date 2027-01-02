//! What moved by itself since the last frame, and where it was.
//!
//! The camera's motion follows from a pixel's depth. A part that moved by
//! itself says where it was instead: this keeps how each part was drawn for one
//! frame, and lists the ones to draw into the motion of
//! [`OverTime`](super::over_time::OverTime).

use std::sync::Arc;

use glam::Mat4;

use super::Draw;
use super::FrameScratch;
use super::Item;
use super::MorphSource;
use super::NONE;
use super::Part;
use super::Sight;
use super::SlopesAt;
use super::over_time::Matrix;
use super::over_time::MovedRecord;
use crate::asset::Asset;
use crate::changes::Viewer;
use crate::protocol::NodeId;
use crate::upload::InstanceRecord;
use crate::world::World;

/// How many texels one joint takes up.
const JOINT: usize = 3;

/// The parts of a scene that moved, while its frames are mixed over time.
#[derive(Default)]
pub(crate) struct Moved {
	/// Whether they are, so that there is anything to do here.
	pub on: bool,
	/// Whether anything in the scene changed since the last frame.
	pub is_new: bool,
	/// Whether that was more than motion that goes on: something appeared, went,
	/// set off, or took on another colour, and no pixel can tell.
	pub is_sudden: bool,
	/// The parts to draw, and one record for each.
	pub(super) records: Vec<MovedRecord>,
	/// Optional stable part key `(node, asset_node, first_index, asset_ptr)`
	/// parallel to `records` for GPU compute-skinned motion matching.
	pub(crate) record_parts: Vec<Option<(NodeId, usize, u32, usize)>>,
	pub(crate) draws: Vec<Draw>,
	/// The kept parts that moved, by their places, and their matrices before.
	pub kept: Vec<(usize, Matrix)>,
	/// The places of those that moved in the last frame, in order.
	kept_last: Vec<usize>,
	/// Reusable scratch buffer for sorting moved kept places without per-frame allocation.
	kept_places: Vec<usize>,
	/// How the models with a pose were drawn, by [`Posed::part`]: in the last
	/// frame, and in this one.
	last: Vec<Posed>,
	pub(crate) now: Vec<Posed>,
	/// How many of the last ones there still are.
	met: usize,
	/// The last frame's texels, which [`Posed`] points into.
	texels: Vec<[f32; 4]>,
	/// Follows a scene of which nothing is kept, and which else would not tell.
	viewer: Viewer,
	changed: Vec<NodeId>,
}

/// How a part of a model with a pose was drawn.
#[derive(Clone, Copy)]
pub(crate) struct Posed {
	/// The model's node, the asset's node, and the first index of the primitive.
	pub(crate) part: (NodeId, usize, u32),
	/// Where the asset is in memory.
	pub(crate) asset: usize,
	/// Frame asset slot and mesh offsets for compute-skinned motion lookup.
	pub(crate) asset_slot: usize,
	pub(crate) base_vertex: u32,
	pub(crate) skin_base: Option<u32>,
	pub(crate) vertex_count: u32,
	model: Matrix,
	/// The first texels of its joints, and of its morph targets, or [`NONE`].
	pub(crate) joints: u32,
	pub(crate) morph: u32,
	pub(crate) morphs: MorphSource,
	/// Whether it moved in that frame.
	moves: bool,
}

impl Moved {
	/// Starts a frame: whatever changes from now on moved in it.
	pub fn begin(&mut self, on: bool) {
		self.on = on;
		self.is_new = false;
		self.is_sudden = false;
	}

	/// Goes on to a frame in which nothing changed. What moved in the last one is
	/// drawn once more, at rest.
	pub fn rest(&mut self) {
		if !self.records.iter().any(MovedRecord::moves) {
			self.records.clear();
			self.record_parts.clear();
			self.draws.clear();
		}

		for record in &mut self.records {
			*record = record.at_rest();
		}

		self.kept_last.clear();

		for posed in &mut self.now {
			posed.moves = false;
		}
	}

	/// Asks `world` itself whether it changed.
	pub fn look_through(&mut self, world: &mut World) {
		if self.on {
			let follows = world.take_redraws(&mut self.viewer, &mut self.changed);
			self.is_new = !follows || !self.changed.is_empty();
			self.is_sudden = self.is_new;
		}
	}

	/// Notes that the kept part at `place` was changed from `last`, if there was
	/// one, to `now`, if there still is.
	pub fn note(
		&mut self,
		place: usize,
		last: Option<&InstanceRecord>,
		now: Option<&InstanceRecord>,
	) {
		if !self.on {
			return;
		}

		match (last, now) {
			(Some(last), Some(now)) if last.model != now.model => {
				self.kept.push((place, last.model));
				self.is_sudden |= self.kept_last.binary_search(&place).is_err();
			}

			(Some(last), Some(now)) => self.is_sudden |= last != now,
			(None, None) => {}
			_ => self.is_sudden = true,
		}
	}

	/// Notes that what is at `place` `now` is a part of a model that something else
	/// stood in for, which `was` there.
	pub fn note_turned(&mut self, place: usize, was: &Mat4, now: Option<&InstanceRecord>) {
		let was = was.to_cols_array_2d();

		if self.on && now.is_some_and(|now| now.model != was) {
			self.kept.push((place, was));
		}
	}

	/// Keeps how things were drawn, before they are worked out again. A scene that
	/// isn't followed, or a frame that isn't its next one, leaves nothing to keep.
	pub fn turn(&mut self, texels: &mut Vec<[f32; 4]>, follows: bool) {
		std::mem::swap(&mut self.last, &mut self.now);
		self.now.clear();
		self.met = 0;
		self.records.clear();
		self.record_parts.clear();
		self.draws.clear();

		if follows {
			std::mem::swap(&mut self.texels, texels);
		} else {
			self.last.clear();
		}
	}

	/// Forgets how the models were drawn that something else stands in for. The
	/// scene says where that comes from.
	pub fn forget_turned(&mut self, world: &World) {
		for (id, asset) in world.turned() {
			let asset = Arc::as_ptr(asset) as usize;
			self.last
				.retain(|posed| posed.part.0 != id || posed.asset == asset);
		}
	}

	/// How the parts of the asset's node `index` were drawn, by their first index.
	fn last_of(&self, id: NodeId, index: usize) -> &[Posed] {
		let start = self
			.last
			.partition_point(|posed| posed.part < (id, index, 0));
		let parts = &self.last[start..];
		&parts[..parts.partition_point(|posed| posed.part <= (id, index, NONE))]
	}
}

impl FrameScratch {
	/// The first texel of what the joints of a model's node were in the last
	/// frame, written once for all its primitives. [`NONE`] if it had none.
	///
	/// `was` is where the parts of `asset` were, if another model was drawn there.
	pub(super) fn push_last_joints(
		&mut self,
		(id, index): (NodeId, usize),
		asset: &Asset,
		was: Option<&[Mat4]>,
	) -> u32 {
		let last = self.moved.last_of(id, index);
		let Some(first) = last.iter().map(|last| last.joints).find(|at| *at != NONE) else {
			return was.map_or(NONE, |was| self.push_joints_from(asset, index, was));
		};

		let first = first as usize;
		let joints = first..first + self.joints.len() * JOINT;
		let Some(joints) = self.moved.texels.get(joints) else {
			return NONE;
		};

		self.texels.extend_from_slice(joints);
		(self.texels.len() - joints.len()) as u32
	}

	/// Writes what the joints of the asset's node `index` were while its parts
	/// were where they `was`.
	fn push_joints_from(&mut self, asset: &Asset, index: usize, was: &[Mat4]) -> u32 {
		let Some(skin) = asset.nodes[index].skin.map(|skin| &asset.skins[skin]) else {
			return NONE;
		};
		let first = self.texels.len() as u32;

		for (joint, inverse) in skin.joints.iter().zip(&skin.inverse_bind) {
			let matrix = was[*joint] * *inverse;
			self.texels
				.extend([0, 1, 2].map(|row| matrix.row(row).to_array()));
		}

		first
	}

	/// Writes once more what the morph targets of a part did in the last frame.
	/// Returns the header's texel, and where the targets are read, which has to be
	/// where the part reads its own.
	fn push_last_shape(&mut self, last: &Posed, item: &Item) -> (u32, MorphSource) {
		let now = (item.record.params[1], item.morphs);

		if last.morph == NONE {
			return (NONE, item.morphs);
		}

		// One draw reads one texture. A face that goes from a few shapes to many
		// moves for a frame as if it had not changed.
		if item.morphs != MorphSource::None && item.morphs != last.morphs {
			return now;
		}

		let header = last.morph as usize;
		let [base, count, active, _] = self.moved.texels[header];

		if last.morphs == MorphSource::Sums {
			return match self.morph_sums.repeat(base as u32, count as u32) {
				Some(first) => (
					self.push_morphs(first, count as u32, &[1.0], SlopesAt::None),
					last.morphs,
				),
				None => now,
			};
		}

		let texels = &self.moved.texels[header..=header + (active as usize).div_ceil(2)];
		self.texels.extend_from_slice(texels);
		((self.texels.len() - texels.len()) as u32, last.morphs)
	}

	/// Notes how `item`, which is `part`, is drawn, and lists it if it may have
	/// moved.
	pub(super) fn trace(&mut self, part: &Part<'_>, item: &Item) {
		let record = &item.record;
		let [joints, morph, ..] = record.params;
		// What has no joints may say there where it stands.
		let joints = if item.variant.skinned { joints } else { NONE };
		let mut posed = Posed {
			part: (part.id, part.index, item.first_index),
			asset: std::ptr::from_ref(part.asset) as usize,
			asset_slot: item.asset,
			base_vertex: (item.vertex_offset / size_of::<crate::asset::Vertex>() as u64) as u32,
			skin_base: item
				.skin_offset
				.map(|offset| (offset / size_of::<crate::asset::SkinVertex>() as u64) as u32),
			vertex_count: item.vertex_count,
			model: record.model,
			joints,
			morph,
			morphs: item.morphs,
			moves: false,
		};

		let last = self.moved.last_of(part.id, part.index);
		let last = last.iter().find(|last| last.part == posed.part).copied();
		let last = last.filter(|last| last.asset == posed.asset);
		let was = part.instance.was.as_ref().filter(|_| last.is_none());
		// Its shape was that of another model, and close enough to its own.
		let last = last.or_else(|| {
			was.map(|was| Posed {
				model: if joints == NONE {
					was[part.index].to_cols_array_2d()
				} else {
					record.model
				},
				joints: part.last_joints,
				moves: true,
				..posed
			})
		});
		posed.moves = last.is_some_and(|last| {
			last.model != posed.model || [joints, morph, last.joints, last.morph] != [NONE; 4]
		});
		self.moved.now.push(posed);
		self.moved.met += usize::from(last.is_some() && was.is_none());
		self.moved.is_sudden |= last.is_none_or(|last| posed.moves && !last.moves);

		let Some(last) = last.filter(|last| posed.moves || last.moves) else {
			return;
		};

		if item.view_mask & 1 == 0 {
			return;
		}

		let (last_morph, morphs) = if was.is_some() {
			(morph, item.morphs)
		} else {
			self.push_last_shape(&last, item)
		};
		let last_joints = if joints == NONE {
			NONE
		} else {
			part.last_joints
		};

		if joints != NONE && last_joints == NONE {
			return;
		}

		let instance = self.moved.records.len() as u32;
		self.moved.records.push(MovedRecord::new(
			record.model,
			last.model,
			[joints, morph, last_joints, last_morph],
		));
		self.moved.record_parts.push(was.is_none().then_some((
			posed.part.0,
			posed.part.1,
			posed.part.2,
			posed.asset,
		)));
		let can_join = self.moved.draws.last_mut().filter(|prev| {
			prev.variant == item.variant
				&& prev.asset == item.asset
				&& prev.first_index == item.first_index
				&& prev.index_count == item.index_count
				&& prev.vertex_offset == item.vertex_offset
				&& prev.skin_offset == item.skin_offset
				&& prev.morphs == morphs
				&& prev.instances.end == instance
		});

		if let Some(prev) = can_join {
			prev.instances.end = instance + 1;
		} else {
			self.moved.draws.push(Draw {
				morphs,
				..item.draw(instance)
			});
		}
	}

	/// Lists the kept parts that `sight` sees and that moved, now or in the last
	/// frame.
	pub(super) fn trace_kept(&mut self, sight: &Sight<'_>) {
		let mut parts = std::mem::take(&mut self.moved.kept);
		let mut places = std::mem::take(&mut self.moved.kept_places);
		places.clear();
		places.extend(parts.iter().map(|(place, _)| *place));
		places.sort_unstable();

		for place in &self.moved.kept_last {
			if places.binary_search(place).is_err()
				&& let Some(record) = self.kept.record_of(*place)
			{
				parts.push((*place, record.model));
			}
		}

		std::mem::swap(&mut self.moved.kept_last, &mut places);
		self.moved.kept_places = places;
		self.moved.is_sudden |= self.moved.met < self.moved.last.len();
		parts.sort_unstable_by_key(|(place, _)| self.kept.group_of(*place));
		let mut open = None;

		for (place, last) in parts.drain(..) {
			let Some(draw) = self.kept.draw_seen(place, sight) else {
				continue;
			};
			let instance = self.moved.records.len() as u32;
			let model = self.kept.record_of(place).map_or(last, |now| now.model);
			self.moved
				.records
				.push(MovedRecord::new(model, last, [NONE; 4]));
			self.moved.record_parts.push(None);
			let group = self.kept.group_of(place);

			if open == Some(group)
				&& let Some(last) = self.moved.draws.last_mut()
			{
				last.instances.end = instance + 1;
				continue;
			}

			self.moved.draws.push(Draw {
				instances: instance..instance + 1,
				..draw
			});
			open = Some(group);
		}

		self.moved.kept = parts;
	}
}
