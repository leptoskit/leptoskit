//! A model's morph targets, for a host that works out its own faces.
//!
//! The game layer reads what a clip does to a face with [`Asset::clip_weights`],
//! adds its own, and hands the result to [`World::shape_model`].

use crate::animation::Pose;
use crate::animation::sample_clip;
use crate::asset::Asset;
use crate::asset::ChannelPath;
use crate::protocol::NodeId;
use crate::world::World;

/// One morph target of one part of a model.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MorphTarget<'a> {
	/// The name in the file, empty when it has none. The meshes of a face each
	/// have a target of their own for a shape they share.
	pub name: &'a str,
	/// Its weight when no clip plays.
	pub rest: f32,
}

impl Asset {
	/// The morph targets of every part, part after part.
	#[must_use]
	pub fn morph_targets(&self) -> Vec<MorphTarget<'_>> {
		let rest = Pose::rest(self).weights;
		let parts = self.nodes.iter().zip(rest);

		parts
			.flat_map(|(node, weights)| {
				let names = node.mesh.map(|mesh| &self.meshes[mesh].target_names);

				weights
					.into_iter()
					.enumerate()
					.map(move |(index, rest)| MorphTarget {
						name: names
							.and_then(|names| names.get(index))
							.map_or("", |name| name),
						rest,
					})
			})
			.collect()
	}

	/// The weight `clip` gives every morph target `time` seconds in, in the
	/// order of [`Self::morph_targets`]. `None` when the model has no such
	/// clip, or the clip moves none of them.
	///
	/// It allocates, so it suits preparing a clip rather than playing one.
	#[must_use]
	pub fn clip_weights(&self, clip: &str, time: f32) -> Option<Vec<f32>> {
		let clip = self.clips.iter().find(|known| known.name == clip)?;
		let is_weights = |channel: &crate::asset::Channel| channel.path == ChannelPath::Weights;

		if !clip.channels.iter().any(is_weights) {
			return None;
		}

		let mut pose = Pose::rest(self);
		sample_clip(clip, time, &mut pose);

		Some(pose.weights.concat())
	}
}

impl World {
	/// Holds morph targets of `node`'s model at weights the caller worked out:
	/// `weights` gives targets, by their index in [`Asset::morph_targets`], and
	/// the weight of each. A target left out keeps the weight it was last
	/// given, or the one its clip gives it.
	///
	/// [`Op::SetMorphWeight`](crate::Op::SetMorphWeight) goes over this.
	/// Returns `false` when the node has no model that has loaded.
	pub fn shape_model(
		&mut self,
		node: NodeId,
		weights: impl IntoIterator<Item = (usize, f32)>,
	) -> bool {
		let Some(held) = self.held_weights(node) else {
			return false;
		};

		for (target, weight) in weights {
			if let Some(held) = held.get_mut(target)
				&& weight.is_finite()
			{
				*held = Some(weight);
			}
		}

		true
	}

	/// Lets go of the morph targets [`Self::shape_model`] held. They go back to
	/// what clips make of them, or their rest.
	pub fn release_shapes(&mut self, node: NodeId) {
		self.drop_held_weights(node);
	}
}
