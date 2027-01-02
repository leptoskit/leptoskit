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
use crate::asset::Clip;
use crate::asset::ClipLabel;
use crate::asset::Primitive;
use crate::asset::Skin;
use crate::asset::SkinVertex;
use crate::gltf;
use crate::gltf::LoadError;
use crate::protocol::NodeId;
use crate::world::World;

/// A part this close to where it was bound, in metres and as a share of a turn,
/// rests there.
const STILL: f32 = 1.0e-3;
/// How far the sizes of a joint may be apart, as a share, and be the same.
const SAME_SIZE: f32 = 0.1;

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
	/// Where it sits while nothing moves it. See [`Asset::bind_pose`] for the
	/// pose the model was made in.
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

	/// Where every part sat when the skin was put on the model, in the order of
	/// [`Asset::parts`].
	///
	/// Nearly always that is where they rest. But a file may rest in any pose,
	/// such as the first moment of its clip, and someone who was saved sitting
	/// down is upright and faces ahead only here. A part that moves no skin is at
	/// rest, and so is every part of a skin that does not say how it was put on.
	///
	/// It allocates, so call it when preparing a model.
	#[must_use]
	pub fn bind_pose(&self) -> Vec<PartPose> {
		let rest = self.rest_matrices();
		let mut bound: Vec<Option<Mat4>> = vec![None; self.nodes.len()];

		for skin in &self.skins {
			let Some(space) = self.bound_in(skin, &rest) else {
				continue;
			};

			for (joint, inverse) in skin.joints.iter().zip(&skin.inverse_bind) {
				if inverse.determinant() != 0.0 {
					bound[*joint].get_or_insert(space * inverse.inverse());
				}
			}
		}

		let mut pose: Vec<PartPose> = self.parts().map(|part| part.rest).collect();
		let roots = self.roots.iter().map(|root| (*root, Mat4::IDENTITY));
		let mut ahead: Vec<(usize, Mat4)> = roots.collect();

		while let Some((index, above)) = ahead.pop() {
			if let Some(bound) = bound[index] {
				let local = above.inverse() * bound;
				let (scale, rotation, translation) = local.to_scale_rotation_translation();
				pose[index] = PartPose {
					translation,
					rotation,
					scale,
				};
			}

			let place = above * pose[index].to_matrix();
			let children = self.nodes[index].children.iter();
			ahead.extend(children.map(|child| (*child, place)));
		}

		pose
	}

	/// From the space `skin` was put on in to the model's. `None` when the model
	/// rests in the pose it had then, or the skin does not say.
	///
	/// A file has no word on that space. In some it is the model's own, and in
	/// others that of whatever the skeleton hangs from, which may be turned and
	/// measured in centimetres. It is the one that has the top of the skeleton
	/// in its right size, and closer to where it rests. If neither has, the top
	/// of the skeleton did not move.
	fn bound_in(&self, skin: &Skin, rest: &[Mat4]) -> Option<Mat4> {
		let joints = || skin.joints.iter().zip(&skin.inverse_bind);
		let mut moved = joints().map(|(joint, inverse)| rest[*joint] * *inverse);
		let back = moved.next()?.inverse();
		let rests_as_bound = moved.all(|moved| (moved * back).abs_diff_eq(Mat4::IDENTITY, STILL));

		if rests_as_bound || joints().all(|(_, inverse)| *inverse == Mat4::IDENTITY) {
			return None;
		}

		let (top, inverse) = joints().find(|(joint, _)| {
			let mut above =
				std::iter::successors(self.nodes[**joint].parent, |part| self.nodes[*part].parent);
			above.all(|part| !skin.joints.contains(&part))
		})?;
		let hangs_from = self.nodes[*top]
			.parent
			.map_or(Mat4::IDENTITY, |part| rest[part]);
		let place = |space: &Mat4| *space * inverse.inverse();
		let size = |place: Mat4| place.determinant().abs().cbrt();
		let is_its_size = |space: &Mat4| {
			let ratio = size(place(space)) / size(rest[*top]);
			(ratio - 1.0).abs() < SAME_SIZE
		};
		let away = |space: &Mat4| place(space).w_axis.distance(rest[*top].w_axis);

		[Mat4::IDENTITY, hangs_from]
			.into_iter()
			.filter(is_its_size)
			.min_by(|one, other| away(one).total_cmp(&away(other)))
			.or_else(|| Some(rest[*top] * *inverse))
	}

	/// Where `clip` puts every part `time` seconds in, in the order of
	/// [`Asset::parts`]. Parts it does not move are at rest. `None` when the
	/// model has no such clip.
	///
	/// It allocates, so it suits preparing a clip rather than playing one.
	#[must_use]
	pub fn clip_pose(&self, clip: &str, time: f32) -> Option<Vec<PartPose>> {
		let clip = self.clip(clip)?;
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

	/// The labels stored with `clip`, in order of their start.
	#[must_use]
	pub fn clip_labels(&self, clip: &str) -> &[ClipLabel] {
		self.clip(clip).map_or(&[], |clip| &clip.labels)
	}

	/// Rewrites a `.glb` or `.gltf` file so that `clip` has these labels, in
	/// place of any it had. Everything else in the file stays.
	///
	/// They are in the animation's `extras`, as
	/// `{"labels": [{"name": "heel_l", "start": 0.1, "end": 0.7}]}`.
	pub fn label_clip(file: &[u8], clip: &str, labels: &[ClipLabel]) -> Result<Vec<u8>, LoadError> {
		gltf::write_labels(file, clip, labels)
	}

	/// The points of the model's surface that `part` moves more than any other
	/// part does, at rest, in the space of the model.
	///
	/// It looks at every vertex, so call it when preparing a model.
	#[must_use]
	pub fn part_points(&self, part: usize) -> Vec<Vec3> {
		let rest = self.rest_matrices();
		let mut points = Vec::new();

		for (index, node) in self.nodes.iter().enumerate() {
			let primitives = node
				.mesh
				.map_or(&[][..], |mesh| &self.meshes[mesh].primitives);
			let skin = node.skin.map(|skin| &self.skins[skin]);

			for primitive in primitives {
				if let Some((skin, base)) = skin.zip(primitive.skin_base) {
					self.skinned_points(primitive, skin, base, (part, rest[part]), &mut points);
				} else if index == part {
					let vertices = self.positions(primitive);
					points.extend(vertices.map(|at| rest[index].transform_point3(at)));
				}
			}
		}

		points
	}

	/// Adds the points of `primitive` that `part`, which rests at `rest`, moves
	/// more than any other joint of `skin` does.
	fn skinned_points(
		&self,
		primitive: &Primitive,
		skin: &Skin,
		base: u32,
		(part, rest): (usize, Mat4),
		points: &mut Vec<Vec3>,
	) {
		let Some(joint) = skin.joints.iter().position(|joint| *joint == part) else {
			return;
		};
		let to_model = rest * skin.inverse_bind[joint];
		let arrays = self.whole();
		let influences = &arrays.skin_vertices[base as usize..];
		let moved = self.positions(primitive).zip(influences);
		let own = moved.filter(|(_, influence)| influence.strongest() == joint);

		points.extend(own.map(|(at, _)| to_model.transform_point3(at)));
	}

	/// The part that moves each vertex of `primitive` most, in the mesh of the
	/// node at `index`.
	pub(crate) fn movers(
		&self,
		index: usize,
		primitive: &Primitive,
	) -> impl Iterator<Item = usize> {
		let skin = self.nodes[index].skin.zip(primitive.skin_base);
		let skin = skin.map(|(skin, base)| (&self.skins[skin].joints, base as usize));
		let arrays = self.whole();

		(0..primitive.vertex_count as usize).map(move |vertex| {
			skin.map_or(index, |(joints, base)| {
				joints[arrays.skin_vertices[base + vertex].strongest()]
			})
		})
	}

	/// Whether the part at `index` is `part`, or hangs from it.
	pub(crate) fn hangs_from(&self, index: usize, part: usize) -> bool {
		std::iter::successors(Some(index), |index| self.nodes[*index].parent)
			.any(|above| above == part)
	}

	fn positions(&self, primitive: &Primitive) -> impl Iterator<Item = Vec3> {
		let first = primitive.base_vertex as usize;
		let arrays = self.whole();

		(first..first + primitive.vertex_count as usize)
			.map(move |vertex| Vec3::from_array(arrays.vertices[vertex].position))
	}

	fn clip(&self, name: &str) -> Option<&Clip> {
		self.clips.iter().find(|clip| clip.name == name)
	}

	/// The matrix from each part's space to the model's, at rest.
	pub(crate) fn rest_matrices(&self) -> Vec<Mat4> {
		let mut matrices = vec![Mat4::IDENTITY; self.nodes.len()];
		let mut ahead: Vec<(usize, Mat4)> = self
			.roots
			.iter()
			.map(|root| (*root, Mat4::IDENTITY))
			.collect();

		while let Some((index, above)) = ahead.pop() {
			let node = &self.nodes[index];
			let local =
				Mat4::from_scale_rotation_translation(node.scale, node.rotation, node.translation);
			matrices[index] = above * local;
			ahead.extend(node.children.iter().map(|child| (*child, matrices[index])));
		}

		matrices
	}
}

impl SkinVertex {
	/// The joint of the skin that moves the vertex most.
	fn strongest(&self) -> usize {
		let most = (1..4).fold(0, |most, next| {
			if self.weights[next] > self.weights[most] {
				next
			} else {
				most
			}
		});
		usize::from(self.joints[most])
	}
}

impl World {
	/// Holds `node`'s model in a pose the caller worked out: `parts` gives
	/// parts, by their index in [`Asset::parts`], and where each sits. A part
	/// left out keeps the place it was last given, or its rest.
	///
	/// The model keeps the pose until the next call, whatever clip it plays;
	/// clips still drive its morph targets, unless [`Self::shape_model`] does.
	/// Returns `false` when the node has no model that has loaded.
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

	/// Draws `model` at `node` in place of its own, such as the same person with
	/// fewer triangles, until [`Self::release_model`] or the next one.
	///
	/// What was asked of the node's parts by name is asked of those of the new
	/// model. What was held is not, as its parts and its morph targets may come
	/// in another order: hold it with [`Self::pose_model`] and
	/// [`Self::shape_model`] right away, or it is at rest. A clip that plays
	/// stops.
	///
	/// A picture that is mixed with the ones before it goes on: each part is taken
	/// to come from where the part of its name was. So the models turn into each
	/// other over a few frames, also while they move.
	///
	/// The first frame that draws a model takes long, because the model has to get
	/// to the GPU. [`Self::prepare_model`] does that ahead.
	///
	/// Returns `false` when the node has no model that has loaded.
	pub fn swap_model(&mut self, node: NodeId, model: &Arc<Asset>) -> bool {
		self.turn_into(node, Some(model))
	}

	/// Has the next frame put `model` on the GPU, though nothing shows it yet, so
	/// that [`Self::swap_model`] is quick later. It stays there for as long as
	/// something holds the [`Arc`].
	pub fn prepare_model(&mut self, model: &Arc<Asset>) {
		self.prepare(model);
	}

	/// The model that is drawn at `node`, once it has loaded.
	#[must_use]
	pub fn model(&self, node: NodeId) -> Option<&Arc<Asset>> {
		self.nodes.get(&node)?.instance.as_ref()?.asset.as_ref()
	}

	/// Lets go of a model that [`Self::pose_model`], [`Self::shape_model`], or
	/// [`Self::swap_model`] held. The node has its own model again, as its clips
	/// show it, or at rest.
	pub fn release_model(&mut self, node: NodeId) {
		self.turn_into(node, None);
		self.drop_held_pose(node);
		self.drop_held_weights(node);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn a_vertex_belongs_to_the_joint_that_moves_it_most() {
		let strongest = |weights| {
			SkinVertex {
				joints: [3, 5, 7, 9],
				weights,
			}
			.strongest()
		};
		assert_eq!(strongest([9, 1, 0, 0]), 3);
		assert_eq!(strongest([1, 4, 9, 2]), 7);
		assert_eq!(strongest([1, 4, 4, 0]), 5, "the first of two alike");
	}
}
