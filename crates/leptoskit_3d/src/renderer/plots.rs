//! Where ground stands.
//!
//! The mask of [`Ground`] lies in its model's own space. A model that was turned
//! or moved takes its mask with it, so the shader has to find the way back from a
//! place in the world.

use glam::Mat4;

use super::NONE;
use crate::asset::Ground;
use crate::changes::NodeMap;
use crate::protocol::NodeId;
use crate::world::Instance;

/// What a point in the world is multiplied by for its x, and for its z, where the
/// mask lies.
type Plot = [[f32; 4]; 2];

/// The plots of the models with ground that isn't at the origin. Each stays at the
/// same texels of the frame's data for as long as its model is there, because the
/// parts that are kept from frame to frame say where it is.
#[derive(Default)]
pub(super) struct Plots {
	rows: Vec<Plot>,
	by_node: NodeMap<u32>,
	/// The rows of models that are gone.
	idle: Vec<u32>,
}

impl Plots {
	/// The first texel of [`Self::texels`]. The one before is nobody's.
	const START: u32 = 1;

	pub fn clear(&mut self) {
		self.rows.clear();
		self.by_node.clear();
		self.idle.clear();
	}

	/// Notes where the model at `id` stands, if it is ground.
	pub fn put(&mut self, id: NodeId, instance: &Instance) {
		let Some(plot) = plot(instance) else {
			if !self.by_node.is_empty() {
				self.remove(id);
			}

			return;
		};
		let (rows, idle) = (&mut self.rows, &mut self.idle);
		let index = *self.by_node.entry(id).or_insert_with(|| {
			idle.pop().unwrap_or_else(|| {
				rows.push(plot);
				rows.len() as u32 - 1
			})
		});
		rows[index as usize] = plot;
	}

	pub fn remove(&mut self, id: NodeId) {
		self.idle.extend(self.by_node.remove(&id));
	}

	/// The first texel of the plot of the model at `id`, or [`NONE`] where its mask
	/// lies in the world.
	pub fn of(&self, id: NodeId) -> u32 {
		if self.by_node.is_empty() {
			return NONE;
		}

		let index = self.by_node.get(&id);
		index.map_or(NONE, |index| Self::START + index * 2)
	}

	/// All of them, to be written from [`Self::START`] on.
	pub fn texels(&self) -> &[[f32; 4]] {
		self.rows.as_flattened()
	}
}

fn plot(instance: &Instance) -> Option<Plot> {
	let asset = instance.asset.as_ref()?;

	if asset.grounds.is_empty() {
		return None;
	}

	let to_mask = Ground::to_mask(instance.root);
	(to_mask != Mat4::IDENTITY).then(|| [0, 2].map(|row| to_mask.row(row).to_array()))
}
