//! A model's parts and clips, for a host that poses the model itself.
//!
//! A scene plays clips on its own with [`Op::Play`](crate::Op::Play). A game
//! that works out its own poses reads the skeleton and the clips from here,
//! and hands each pose to [`World::pose_model`].

use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;

use crate::animation::Pose;
use crate::animation::sample_clip;
use crate::asset::Asset;
use crate::protocol::NodeId;
use crate::protocol::Transform;
use crate::world::World;

/// Where a part sits inside its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartPose {
	/// The part's origin in its parent's space.
	pub translation: Vec3,
	/// Its unit rotation in its parent's space.
	pub rotation: Quat,
	/// Its scale in its parent's space.
	pub scale: Vec3,
}

impl PartPose {
	/// The matrix from the part's space to its parent's.
	#[must_use]
	pub fn to_matrix(self) -> Mat4 {
		Mat4::from_scale_rotation_translation(self.scale, self.rotation, self.translation)
	}
}

/// One of a model's parts: a node of its file, such as a joint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part<'a> {
	/// The part's name in the file.
	pub name: &'a str,
	/// The part it hangs from, as an index into [`Asset::parts`].
	pub parent: Option<usize>,
	/// Where it sits in the pose the model was made in.
	pub rest: PartPose,
}

impl Asset {
	/// The model's parts in file order. A skeleton's joints are among them.
	pub fn parts(&self) -> impl ExactSizeIterator<Item = Part<'_>> {
		self.nodes.iter().map(|node| Part {
			name: &node.name,
			parent: node.parent,
			rest: PartPose {
				translation: node.translation,
				rotation: node.rotation,
				scale: node.scale,
			},
		})
	}

	/// Where `clip` puts every part `time` seconds in, in the order of
	/// [`Asset::parts`]. Parts it does not move are at rest. `None` when the
	/// model has no such clip.
	///
	/// It allocates, so it suits preparing a clip rather than playing one.
	#[must_use]
	pub fn clip_pose(&self, clip: &str, time: f32) -> Option<Vec<PartPose>> {
		let clip = self.clips.iter().find(|existing| existing.name == clip)?;
		let mut pose = Pose::rest(self);
		sample_clip(clip, time, &mut pose);

		let transforms = pose.translation.iter().zip(&pose.rotation).zip(&pose.scale);
		Some(
			transforms
				.map(|((translation, rotation), scale)| PartPose {
					translation: *translation,
					rotation: *rotation,
					scale: *scale,
				})
				.collect(),
		)
	}
}

impl World {
	/// Every node that shows a loaded model: the node, its model, and where the
	/// node is in its parent. In no particular order.
	pub fn models(&self) -> impl Iterator<Item = (NodeId, &Arc<Asset>, Transform)> {
		self.shown_models()
	}

	/// Holds `node`'s model in a pose the caller worked out: `parts` gives
	/// parts, by their index in [`Asset::parts`], and where each sits. A part
	/// left out keeps the place it was last given, or its rest.
	///
	/// The model keeps the pose until the next call, whatever clip it plays;
	/// clips still drive its morph targets. Returns `false` when the node has
	/// no model that has loaded.
	pub fn pose_model(
		&mut self,
		node: NodeId,
		parts: impl IntoIterator<Item = (usize, PartPose)>,
	) -> bool {
		let Some(held) = self.held_pose(node) else {
			return false;
		};

		for (part, place) in parts {
			if part < held.rotation.len() {
				held.translation[part] = place.translation;
				held.rotation[part] = place.rotation;
				held.scale[part] = place.scale;
			}
		}

		true
	}

	/// Lets go of a model [`Self::pose_model`] held. It goes back to what its
	/// clips show, or its rest.
	pub fn release_model(&mut self, node: NodeId) {
		self.drop_held_pose(node);
	}
}
