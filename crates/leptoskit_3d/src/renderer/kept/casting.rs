//! The shadows of what is kept: which parts cast into which shadow maps.
//!
//! Only which maps a part is in changes when the sun or the camera moves. So
//! the parts that cast are counted into place, by map and by what one draw can
//! draw, and only those that moved or changed places go to the GPU.

use std::ops::Range;

use super::Dirty;
use super::Group;
use super::Kept;
use super::Missing;
use super::NONE;
use super::Use;
use super::record_dirty_run;
use super::send;
use crate::asset::AlphaMode;
use crate::asset::MaskShadow;
use crate::asset::Vertex;
use crate::casters::Caster;
use crate::casters::CasterList;
use crate::casters::CasterRecord;
use crate::casters::Mark;
use crate::gpu::Gpu;
use crate::morph_sums::MorphSource;

/// How many bytes an instance has.
const RECORD: usize = size_of::<CasterRecord>();
/// Maximum disjoint dirty spans uploaded separately before falling back to one contiguous write.
const MAX_PARTIAL_RUNS: usize = 16;
/// Maximum dirty caster indices tracked before falling back to one contiguous write.
const MAX_PARTIAL_DIRTY: usize = 128;

#[derive(Default)]
pub(in crate::renderer) struct Casting {
	/// The parts that cast in this frame, each with a bit for each of its maps.
	pub(super) parts: Vec<(u32, u32)>,
	/// Where the next instance goes, for each kind of caster in each map.
	next: Vec<u32>,
	/// The part that each instance on the GPU is of.
	pub(super) instances: Vec<u32>,
	/// Reusable dirty instance indices collected during `list_casters` for partial uploads.
	dirty_indices: Vec<usize>,
	/// Reusable coalesced dirty instance upload spans for partial shadow updates.
	dirty_runs: Vec<Range<usize>>,
	/// Its casters are kinds: one for all the parts that one draw can draw.
	pub(in crate::renderer) list: CasterList,
}

impl Group {
	/// What its parts are to a shadow map, which knows nothing of colours.
	fn caster(&self, uses: &[Use]) -> Caster {
		let material = self.batch.material;
		let asset = &uses[self.slot].asset;
		let (alpha, shadow) = (
			asset.materials[material].alpha,
			asset.materials[material].mask_shadow,
		);
		let is_cut_out = matches!(alpha, AlphaMode::Mask(_));

		let hidden = if is_cut_out || self.batch.variant.double_sided || self.open_edges {
			0
		} else if self.batch.variant.mirrored {
			2
		} else {
			1
		};

		Caster {
			maps: 0,
			asset: self.slot,
			cutout: is_cut_out.then_some(material),
			hidden,
			by_alpha: is_cut_out && shadow == MaskShadow::ByAlpha,
			first_index: self.batch.first_index,
			index_count: self.index_count,
			vertex_count: 0,
			vertex_offset: u64::from(self.batch.base_vertex) * size_of::<Vertex>() as u64,
			skin_offset: None,
			morphs: MorphSource::None,
			batchable: true,
			record: CasterRecord::default(),
		}
	}
}

impl Kept {
	/// Finds out which groups cast alike.
	pub(super) fn sort_casters(&mut self) {
		let mut casters: Vec<(Caster, u32)> = self
			.group_index
			.values()
			.map(|index| (self.groups[*index as usize].caster(&self.uses), *index))
			.collect();
		casters.sort_by(|(a, _), (b, _)| a.order(b));
		let mut kinds: Vec<Caster> = Vec::new();

		for (caster, group) in casters {
			if kinds.last().is_none_or(|last| last.order(&caster).is_ne()) {
				kinds.push(caster);
			}

			self.groups[group as usize].casts_as = kinds.len() - 1;
		}

		self.casting.list.set_kinds(kinds);
	}

	/// What the part at `place` adds to the marks of its shadow maps, where its asset
	/// has this `id`.
	pub(super) fn mark_part(&mut self, place: usize, id: u64) {
		let tag = self.tags[place];

		if tag.casts {
			let caster = Caster {
				record: self.caster_record(place as u32),
				..self.groups[tag.group as usize].caster(&self.uses)
			};
			self.marks[place] = Mark::of(&caster, id);
		}
	}

	/// Lists what casts into each of `maps` shadow maps, and has the instances on
	/// the GPU match.
	pub(in crate::renderer) fn cast(&mut self, maps: usize, gpu: &Gpu) {
		if !self.dirty.take(Dirty::CASTING) {
			return;
		}

		let count: u32 = self
			.casting
			.parts
			.iter()
			.map(|(_, maps)| maps.count_ones())
			.sum();
		let buffer = &mut self.casting.list.instances;

		if buffer.reserve(gpu.device(), u64::from(count) * RECORD as u64) {
			self.casting.instances.clear();
		}

		let missing = self.list_casters(maps);

		if missing.is_empty() {
			return;
		}

		if !self.casting.dirty_runs.is_empty() && self.casting.dirty_runs.len() <= MAX_PARTIAL_RUNS
		{
			for idx in 0..self.casting.dirty_runs.len() {
				let run = self.casting.dirty_runs[idx].clone();
				let records = self.casting.instances[run.clone()]
					.iter()
					.map(|place| bytemuck::cast(self.caster_record(*place)));
				send::<RECORD>(&self.casting.list.instances, gpu, run.start, records);
			}
		} else {
			let records = self.casting.instances[missing.clone()]
				.iter()
				.map(|place| bytemuck::cast(self.caster_record(*place)));
			send::<RECORD>(&self.casting.list.instances, gpu, missing.start, records);
		}
	}

	/// Lists what casts into each of `maps` shadow maps. Returns the instances to
	/// upload: from the first that is not on the GPU to the last.
	fn list_casters(&mut self, maps: usize) -> Range<usize> {
		let Casting {
			parts,
			next,
			instances,
			dirty_indices,
			dirty_runs,
			list,
		} = &mut self.casting;
		let kinds = list.kinds();
		let (tags, groups) = (&self.tags, &self.groups);
		let kind = |place: u32| groups[tags[place as usize].group as usize].casts_as;

		dirty_indices.clear();
		dirty_runs.clear();
		next.clear();
		next.resize(maps * kinds, 0);

		for (place, maps) in &*parts {
			let kind = kind(*place);
			each_map(*maps, |map| next[map * kinds + kind] += 1);
		}

		instances.resize(list.lay_out(maps, next), NONE);
		let mut missing = Missing::among(instances.len());
		let marks = list.marks(maps);
		let mut overflowed = false;

		for (place, maps) in &*parts {
			let kind = kind(*place);
			let changed = self.changed_in[*place as usize] == self.frames;
			let mark = self.marks[*place as usize];

			each_map(*maps, |map| {
				let next = &mut next[map * kinds + kind];
				let instance = *next as usize;
				*next += 1;
				let before = std::mem::replace(&mut instances[instance], *place);
				let dirty = before != *place || changed;
				missing.add_if(dirty, instance);
				track_dirty_caster(dirty, instance, dirty_indices, &mut overflowed);
				marks[map] = marks[map].and(mark);
			});
		}

		coalesce_dirty_casters(dirty_indices, dirty_runs, overflowed);
		missing.range()
	}

	pub(super) fn caster_record(&self, place: u32) -> CasterRecord {
		CasterRecord::from_col_matrix(self.records[place as usize].model, [NONE; 2])
	}
}

fn track_dirty_caster(
	dirty: bool,
	instance: usize,
	dirty_indices: &mut Vec<usize>,
	overflowed: &mut bool,
) {
	if !dirty || *overflowed {
		return;
	}

	if dirty_indices.len() < MAX_PARTIAL_DIRTY {
		dirty_indices.push(instance);
	} else {
		*overflowed = true;
	}
}

fn coalesce_dirty_casters(
	dirty_indices: &mut [usize],
	dirty_runs: &mut Vec<Range<usize>>,
	overflowed: bool,
) {
	if overflowed || dirty_indices.is_empty() {
		return;
	}

	dirty_indices.sort_unstable();

	for &index in dirty_indices.iter() {
		record_dirty_run(dirty_runs, index);
	}
}

fn each_map(mut maps: u32, mut each: impl FnMut(usize)) {
	while maps != 0 {
		each(maps.trailing_zeros() as usize);
		maps &= maps - 1;
	}
}
