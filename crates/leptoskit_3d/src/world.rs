//! The retained scene: the guest's nodes, the model instances among them,
//! their animation, the camera, and the light. It holds no GPU objects, so
//! it can be driven and tested without a device.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Arc;
use std::sync::Weak;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;

use crate::animation::Animator;
use crate::animation::Pose;
use crate::asset::Asset;
use crate::changes::NodeMap;
use crate::changes::Redraws;
use crate::changes::Viewer;
use crate::probes::LightProbes;
use crate::protocol::*;
use crate::sanitize::*;

/// The most time that passes in one [`World::advance`], in seconds.
pub(crate) const LONGEST_ADVANCE: f64 = 0.25;

/// `elapsed` as time that can go by, which is none for what is no time at all.
pub(crate) fn passing(elapsed: f64) -> f64 {
	if elapsed.is_finite() {
		elapsed.max(0.0)
	} else {
		0.0
	}
}

/// A part's material changes, resolved from every `SetMaterial` that covers
/// it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Overrides {
	pub color: [f32; 4],
	pub emissive: Option<[f32; 3]>,
	pub emissive_strength: Option<f32>,
	pub opacity: f32,
	pub rim: Rim,
	pub blend: Blend,
	/// How wet it is, from 0 to 1.
	pub wetness: f32,
	/// The line, from the last `SetInk` that covers the part.
	pub ink: PartInk,
}

impl Default for Overrides {
	fn default() -> Self {
		Self {
			color: [1.0; 4],
			emissive: None,
			emissive_strength: None,
			opacity: 1.0,
			rim: Rim {
				color: [1.0; 3],
				strength: 0.0,
				power: 2.0,
			},
			blend: Blend::Normal,
			wetness: 0.0,
			ink: PartInk::default(),
		}
	}
}

impl Overrides {
	/// Applies the fields an override sets, leaving the others as they were.
	fn apply(&mut self, change: &MaterialOverride) {
		if let Some(color) = change.color {
			self.color = color;
		}

		if change.emissive.is_some() {
			self.emissive = change.emissive;
		}

		if change.emissive_strength.is_some() {
			self.emissive_strength = change.emissive_strength;
		}

		if let Some(opacity) = change.opacity {
			self.opacity = opacity;
		}

		if let Some(rim) = change.rim {
			self.rim = rim;
		}
	}
}

fn merge(into: &mut MaterialOverride, change: &MaterialOverride) {
	into.color = change.color.or(into.color);
	into.emissive = change.emissive.or(into.emissive);
	into.emissive_strength = change.emissive_strength.or(into.emissive_strength);
	into.opacity = change.opacity.or(into.opacity);
	into.rim = change.rim.or(into.rim);
}

/// The base name of a glTF material before the first `.` (`cloth.001` ->
/// `cloth`).
pub(crate) fn material_base_name(name: &str) -> &str {
	name.split('.').next().unwrap_or(name)
}

impl PrintOverride {
	/// Overlays `other` on top of `self`, field by field: every `Some` field in
	/// `other` wins, while `None` keeps `self`'s value.
	pub(crate) fn overlay(&mut self, other: &Self) {
		self.lit = other.lit.or(self.lit);
		self.shade = other.shade.or(self.shade);
		self.deep = other.deep.or(self.deep);
		self.spot = other.spot.or(self.spot);
		self.mode = other.mode.or(self.mode);
		self.hatch_min = other.hatch_min.or(self.hatch_min);
		self.hatch_per_m = other.hatch_per_m.or(self.hatch_per_m);
		self.cross_hatch = other.cross_hatch.or(self.cross_hatch);

		self.specular = other.specular.or(self.specular);
		self.rim = other.rim.or(self.rim);
		self.ink_weight = other.ink_weight.or(self.ink_weight);
		self.knockout = other.knockout.or(self.knockout);
		self.boil_step = other.boil_step.or(self.boil_step);
	}
}

/// A part's offset, as the pose composes it.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Motion {
	translation: Vec3,
	rotation: Quat,
	scale: Vec3,
}

impl Motion {
	const IDENTITY: Self = Self {
		translation: Vec3::ZERO,
		rotation: Quat::IDENTITY,
		scale: Vec3::ONE,
	};

	fn from_transform(transform: &Transform) -> Self {
		Self {
			translation: Vec3::from(transform.translation),
			rotation: Quat::from_array(transform.rotation),
			scale: Vec3::from(transform.scale),
		}
	}

	/// The motion `t` of the way from `self` to `to`, along a straight line
	/// and the shorter arc.
	fn towards(self, to: Self, t: f32) -> Self {
		Self {
			translation: self.translation.lerp(to.translation, t),
			rotation: self.rotation.slerp(to.rotation, t),
			scale: self.scale.lerp(to.scale, t),
		}
	}

	fn to_transform(self) -> Transform {
		Transform {
			translation: self.translation.to_array(),
			rotation: self.rotation.to_array(),
			scale: self.scale.to_array(),
		}
	}
}

/// A node on its way to a transform, after [`Op::EaseTransform`].
#[derive(Clone, Copy, Debug)]
struct Ease {
	from: Motion,
	to: Transform,
	seconds: f32,
	elapsed: f32,
	easing: Easing,
}

impl Ease {
	/// Moves `elapsed` seconds further along the way: where the node is now,
	/// and whether it has arrived.
	fn advance(&mut self, elapsed: f32) -> (Transform, bool) {
		self.elapsed = (self.elapsed + elapsed).min(self.seconds);

		if self.elapsed >= self.seconds {
			// Exactly where it was sent, not a blend that nearly lands there.
			return (self.to, true);
		}

		let t = self.easing.apply(self.elapsed / self.seconds);
		let motion = self.from.towards(Motion::from_transform(&self.to), t);
		(motion.to_transform(), false)
	}
}

/// A part the guest has moved, and how far it is on its way.
#[derive(Clone, Copy, Debug)]
struct PartOffset {
	/// The asset node it moves, once the asset has loaded, when it has the
	/// part.
	node: Option<usize>,
	from: Motion,
	to: Motion,
	seconds: f32,
	elapsed: f32,
}

impl PartOffset {
	/// Where the part is on its way now.
	fn current(&self) -> Motion {
		if self.elapsed >= self.seconds {
			self.to
		} else {
			self.from.towards(self.to, self.elapsed / self.seconds)
		}
	}

	fn is_moving(&self) -> bool {
		self.elapsed < self.seconds
	}
}

/// The most material, visibility, or morph settings one instance keeps.
const MAX_SETTINGS: usize = 1024;

/// A model in the scene: what the guest asked of it, and once its asset has
/// loaded, its pose.
pub(crate) struct Instance {
	pub asset_id: AssetId,
	pub asset: Option<Arc<Asset>>,
	/// The model it was spawned with, while another one stands in for it.
	own: Option<Arc<Asset>>,
	pub cast_shadow: bool,
	parts_visible: BTreeMap<String, bool>,
	materials: Vec<(Option<String>, MaterialOverride)>,
	blends: Vec<(Option<String>, Blend)>,
	wetnesses: Vec<(Option<String>, f32)>,
	inks: Vec<(Option<String>, PartInk)>,
	print_all: PrintOverride,
	print_materials: BTreeMap<String, PrintOverride>,
	print_parts: Vec<(String, PrintOverride)>,
	morphs: BTreeMap<(Option<String>, String), f32>,
	offsets: BTreeMap<String, PartOffset>,
	pending_play: Option<Play>,
	animator: Animator,
	/// Whether it was told to play something that no time has passed for.
	has_begun: bool,
	/// How long that has gone on by the end of the next advance, if it is not as
	/// long as everything else.
	plays_for: Option<f64>,
	rest: Option<Pose>,
	pub pose: Option<Pose>,
	/// The places the host holds the parts in, over any clip.
	held: Option<Pose>,
	/// The weights the host holds morph targets at, over any clip, part after
	/// part. Empty when it holds none.
	held_weights: Vec<Option<f32>>,
	/// Where the whole model stands, and what [`Self::world`] starts from.
	pub root: Mat4,
	/// Per asset node, once loaded.
	pub world: Vec<Mat4>,
	/// The same for the last frame, in the first one that draws another model
	/// here. The model of the last frame had other parts.
	pub was: Option<Vec<Mat4>>,
	/// Whether `world` is where the parts are.
	is_placed: bool,
	/// The walk through the parts, kept so that a frame allocates nothing.
	walk: Vec<(usize, Mat4)>,
	pub hidden: Vec<bool>,
	pub overrides: Vec<Overrides>,
	/// Pre-resolved relief-print overrides (`All` overlaid by `Material`) per
	/// asset material, shared with each frame that draws the instance.
	pub print_by_material: Arc<[PrintOverride]>,
	/// Pre-resolved relief-print overrides (`Part` subtrees) per asset node,
	/// shared with each frame that draws the instance.
	pub print_by_node: Arc<[PrintOverride]>,
	manual_weights: Vec<Vec<Option<f32>>>,
	touched: Vec<usize>,
}

impl Instance {
	fn new(asset_id: AssetId) -> Self {
		Self {
			asset_id,
			asset: None,
			own: None,
			cast_shadow: true,
			parts_visible: BTreeMap::new(),
			materials: Vec::new(),
			blends: Vec::new(),
			wetnesses: Vec::new(),
			inks: Vec::new(),
			print_all: PrintOverride::default(),
			print_materials: BTreeMap::new(),
			print_parts: Vec::new(),
			morphs: BTreeMap::new(),
			offsets: BTreeMap::new(),
			pending_play: None,
			animator: Animator::default(),
			has_begun: false,
			plays_for: None,
			rest: None,
			pose: None,
			held: None,
			held_weights: Vec::new(),
			root: Mat4::IDENTITY,
			world: Vec::new(),
			was: None,
			is_placed: false,
			walk: Vec::new(),
			hidden: Vec::new(),
			overrides: Vec::new(),
			print_by_material: Arc::from([]),
			print_by_node: Arc::from([]),
			manual_weights: Vec::new(),
			touched: Vec::new(),
		}
	}

	fn bind(&mut self, asset: Arc<Asset>) {
		let rest = Pose::rest(&asset);
		self.pose = Some(rest.clone());
		self.rest = Some(rest);
		self.world = vec![Mat4::IDENTITY; asset.nodes.len()];
		self.asset = Some(asset);
		self.resolve_visibility();
		self.resolve_materials();
		self.resolve_morphs();

		self.resolve_offsets();

		if let Some(play) = self.pending_play.take() {
			self.play(&play);
		}
	}

	/// Goes on as `asset`, whose parts are where those of the same names are. The
	/// others are where they rest on the parts they hang from, under `root`.
	fn turn_into(&mut self, asset: &Arc<Asset>, root: Mat4) {
		let mut world = vec![root; asset.nodes.len()];
		let mut ahead: Vec<(usize, Mat4)> = asset.roots.iter().map(|part| (*part, root)).collect();

		while let Some((part, above)) = ahead.pop() {
			let node = &asset.nodes[part];
			let old = self.asset.as_ref();
			let same = old.and_then(|old| old.node_named(&node.name));
			world[part] = same.map_or_else(
				|| {
					let (scale, turn, at) = (node.scale, node.rotation, node.translation);
					above * Mat4::from_scale_rotation_translation(scale, turn, at)
				},
				|same| self.world[same],
			);
			ahead.extend(node.children.iter().map(|child| (*child, world[part])));
		}

		self.animator = Animator::default();
		self.held = None;
		self.held_weights.clear();
		self.bind(Arc::clone(asset));
		self.was = self.is_placed.then(|| world.clone());
		self.world = world;
	}

	/// The asset nodes under `part`, itself included, or every node when
	/// `part` is `None`. Empty when the part does not exist.
	fn subtree(asset: &Asset, part: Option<&str>) -> Vec<usize> {
		let starts: Vec<usize> = match part {
			None => asset.roots.clone(),
			Some(name) => asset.node_named(name).into_iter().collect(),
		};

		let mut nodes = Vec::new();
		let mut stack = starts;

		while let Some(node) = stack.pop() {
			nodes.push(node);
			stack.extend(asset.nodes[node].children.iter().copied());
		}

		nodes
	}

	fn resolve_visibility(&mut self) {
		let Some(asset) = &self.asset else {
			return;
		};
		self.hidden = vec![false; asset.nodes.len()];

		for (part, visible) in &self.parts_visible {
			if *visible {
				continue;
			}

			for node in Self::subtree(asset, Some(part)) {
				self.hidden[node] = true;
			}
		}
	}

	fn resolve_materials(&mut self) {
		let Some(asset) = &self.asset else {
			return;
		};
		self.overrides = vec![Overrides::default(); asset.nodes.len()];

		for (part, change) in &self.materials {
			for node in Self::subtree(asset, part.as_deref()) {
				self.overrides[node].apply(change);
			}
		}

		for (part, blend) in &self.blends {
			for node in Self::subtree(asset, part.as_deref()) {
				self.overrides[node].blend = *blend;
			}
		}

		for (part, wetness) in &self.wetnesses {
			for node in Self::subtree(asset, part.as_deref()) {
				self.overrides[node].wetness = *wetness;
			}
		}

		for (part, ink) in &self.inks {
			for node in Self::subtree(asset, part.as_deref()) {
				let line = &mut self.overrides[node].ink;
				line.weight = ink.weight.or(line.weight);
				line.color = ink.color.or(line.color);
			}
		}

		self.print_by_material = asset
			.materials
			.iter()
			.map(|material| {
				let mut resolved = self.print_all;
				let base = material_base_name(&material.name);
				let exact = (base != material.name).then_some(material.name.as_str());

				// The base name (`cloth` for `cloth.001`), then the exact
				// name over it, field by field.
				for name in std::iter::once(base).chain(exact) {
					if let Some(by_material) = self.print_materials.get(name) {
						resolved.overlay(by_material);
					}
				}

				resolved
			})
			.collect();

		let mut by_node = vec![PrintOverride::default(); asset.nodes.len()];

		for (part, change) in &self.print_parts {
			for node in Self::subtree(asset, Some(part)) {
				by_node[node].overlay(change);
			}
		}

		self.print_by_node = by_node.into();
	}

	/// Replaces the relief-print override for `target`. Setting
	/// [`PrintOverride::default`] clears that target back to inheriting from
	/// broader targets.
	fn set_print(&mut self, target: PrintTarget, print: PrintOverride) {
		match target {
			PrintTarget::All => self.print_all = print,
			PrintTarget::Material(material) => {
				if print == PrintOverride::default() {
					self.print_materials.remove(&material);
				} else if self.print_materials.len() < MAX_SETTINGS
					|| self.print_materials.contains_key(&material)
				{
					self.print_materials.insert(material, print);
				}
			}
			PrintTarget::Part(part) => {
				self.print_parts.retain(|(existing, _)| *existing != part);

				if print != PrintOverride::default() && self.print_parts.len() < MAX_SETTINGS {
					self.print_parts.push((part, print));
				}
			}
		}

		self.resolve_materials();
	}

	/// Replaces the blend set for `part`, or adds it while there is room. A
	/// later setting wins where parts overlap.
	fn set_blend(&mut self, part: Option<String>, blend: Blend) {
		self.blends.retain(|(existing, _)| *existing != part);

		if self.blends.len() < MAX_SETTINGS {
			self.blends.push((part, blend));
		}

		self.resolve_materials();
	}

	/// Replaces the wetness set for `part`, or adds it while there is room. A
	/// later setting wins where parts overlap.
	fn set_wetness(&mut self, part: Option<String>, wetness: f32) {
		self.wetnesses.retain(|(existing, _)| *existing != part);

		if self.wetnesses.len() < MAX_SETTINGS {
			self.wetnesses.push((part, wetness));
		}

		self.resolve_materials();
	}

	/// Replaces the line set for `part`, or adds it while there is room. A
	/// later setting wins where parts overlap, field by field, so a field
	/// left `None` keeps what a wider setting gave it.
	fn set_ink(&mut self, part: Option<String>, ink: PartInk) {
		self.inks.retain(|(existing, _)| *existing != part);

		if ink != PartInk::default() && self.inks.len() < MAX_SETTINGS {
			self.inks.push((part, ink));
		}

		self.resolve_materials();
	}

	/// Applies morph weights set by name before the asset loaded, now that
	/// its meshes say which target each name is.
	fn resolve_morphs(&mut self) {
		let Some(asset) = &self.asset else {
			return;
		};
		self.manual_weights = asset
			.nodes
			.iter()
			.map(|node| {
				node.mesh
					.map(|mesh| vec![None; asset.meshes[mesh].weights.len()])
					.unwrap_or_default()
			})
			.collect();

		for ((part, target), weight) in &self.morphs {
			for node in Self::subtree(asset, part.as_deref()) {
				for index in target_indices(asset, node, target) {
					self.manual_weights[node][index] = Some(*weight);
				}
			}
		}
	}

	/// Finds the node each offset moves, now that the asset says which
	/// node each name is.
	fn resolve_offsets(&mut self) {
		let Some(asset) = &self.asset else {
			return;
		};

		for (part, offset) in &mut self.offsets {
			offset.node = asset.node_named(part);
		}
	}

	/// Starts `part` on its way to `offset` from where it is now, or puts it
	/// there at once.
	fn set_part_offset(&mut self, part: String, offset: &Transform, seconds: f32) {
		let to = Motion::from_transform(offset);
		let from = self
			.offsets
			.get(&part)
			.map_or(Motion::IDENTITY, PartOffset::current);

		if seconds <= 0.0 && to == Motion::IDENTITY {
			self.offsets.remove(&part);

			return;
		}

		if !self.offsets.contains_key(&part) && !self.has_room(self.offsets.len(), &part) {
			return;
		}

		let node = self
			.asset
			.as_ref()
			.and_then(|asset| asset.node_named(&part));
		self.offsets.insert(
			part,
			PartOffset {
				node,
				from,
				to,
				seconds: seconds.max(0.0),
				elapsed: 0.0,
			},
		);
	}

	/// Composes every offset onto the pose, in each part's own frame, and
	/// forgets the ones that have come back to rest.
	fn apply_offsets(&mut self, elapsed: f32) {
		let Some(pose) = &mut self.pose else {
			return;
		};

		for offset in self.offsets.values_mut() {
			offset.elapsed = (offset.elapsed + elapsed).min(offset.seconds);
			let Some(node) = offset.node else {
				continue;
			};
			let motion = offset.current();
			let (rotation, scale) = (pose.rotation[node], pose.scale[node]);
			pose.translation[node] += rotation * (scale * motion.translation);
			pose.rotation[node] = (rotation * motion.rotation).normalize();

			pose.scale[node] = scale * motion.scale;
		}

		self.offsets
			.retain(|_, offset| offset.is_moving() || offset.to != Motion::IDENTITY);
	}

	fn play(&mut self, play: &Play) {
		let Some(asset) = &self.asset else {
			self.pending_play = Some(play.clone());

			return;
		};

		if let Some(index) = asset.clips.iter().position(|clip| clip.name == play.clip) {
			let duration = asset.clips[index].duration;
			self.animator.play(index, play, duration);
			self.has_begun = true;
			self.plays_for = None;
		}
	}

	/// Whether a setting for `part` can join the `kept` others. There are only
	/// so many names that the model has, so those always can.
	fn has_room(&self, kept: usize, part: &str) -> bool {
		kept < MAX_SETTINGS
			|| self
				.asset
				.as_ref()
				.is_some_and(|asset| asset.node_named(part).is_some())
	}

	fn set_part_visible(&mut self, part: String, visible: bool) {
		if self.parts_visible.contains_key(&part) || self.has_room(self.parts_visible.len(), &part)
		{
			self.parts_visible.insert(part, visible);
			self.resolve_visibility();
		}
	}

	fn stop(&mut self, fade: f32) {
		self.pending_play = None;
		self.animator.stop(fade);
	}

	fn set_morph(&mut self, part: Option<String>, target: String, weight: f32) {
		let key = (part, target);

		if self.morphs.len() < MAX_SETTINGS || self.morphs.contains_key(&key) {
			self.morphs.insert(key, weight);
			self.resolve_morphs();
		}
	}

	/// Merges a material change into the one already set for `part`, or adds
	/// it while there is room.
	fn set_material(&mut self, part: Option<String>, material: &MaterialOverride) {
		let full = self.materials.len() >= MAX_SETTINGS;
		let existing = self
			.materials
			.iter_mut()
			.find(|(existing, _)| *existing == part);

		match existing {
			Some((_, existing)) => merge(existing, material),

			None if !full => self.materials.push((part, *material)),
			None => return,
		}

		self.resolve_materials();
	}

	/// Advances the animation and samples the pose. Returns the clips played
	/// once that finished.
	fn advance(&mut self, elapsed: f64) -> Vec<String> {
		let (Some(asset), Some(rest), Some(pose)) = (&self.asset, &self.rest, &mut self.pose)
		else {
			return Vec::new();
		};
		self.has_begun = false;
		let newest = self.plays_for.take().unwrap_or(elapsed);
		let advance = self.animator.advance(asset, elapsed, newest);

		if self.animator.is_active() {
			self.animator.sample(asset, rest, pose, &mut self.touched);
		} else {
			pose.translation.copy_from_slice(&rest.translation);

			pose.rotation.copy_from_slice(&rest.rotation);
			pose.scale.copy_from_slice(&rest.scale);

			for (weights, rest) in pose.weights.iter_mut().zip(&rest.weights) {
				weights.copy_from_slice(rest);
			}
		}

		if let Some(held) = &self.held {
			pose.copy_places_from(held);
		}

		let weights = pose.weights.iter_mut().flatten();

		for (weight, held) in weights.zip(&self.held_weights) {
			*weight = held.unwrap_or(*weight);
		}

		for (weights, manual) in pose.weights.iter_mut().zip(&self.manual_weights) {
			for (weight, manual) in weights.iter_mut().zip(manual) {
				if let Some(manual) = manual {
					*weight = *manual;
				}
			}
		}

		let finished = advance
			.finished
			.into_iter()
			.map(|clip| asset.clips[clip].name.clone())
			.collect();
		self.apply_offsets(elapsed as f32);

		finished
	}

	/// Computes every asset node's world matrix under `root`.
	fn update_world(&mut self, root: Mat4) {
		self.root = root;
		let (Some(asset), Some(pose)) = (&self.asset, &self.pose) else {
			return;
		};
		self.is_placed = true;
		self.walk.clear();
		self.walk
			.extend(asset.roots.iter().map(|node| (*node, root)));

		while let Some((node, parent)) = self.walk.pop() {
			let local = Mat4::from_scale_rotation_translation(
				pose.scale[node],
				pose.rotation[node],
				pose.translation[node],
			);
			let world = parent * local;
			self.world[node] = world;

			for child in &asset.nodes[node].children {
				self.walk.push((*child, world));
			}
		}
	}

	/// Whether this instance would change if time moved.
	fn is_moving(&self) -> bool {
		self.animator.is_moving() || self.offsets.values().any(PartOffset::is_moving)
	}
}

/// From the space of a node to that of what it hangs from.
fn local_matrix(transform: &Transform) -> Mat4 {
	Mat4::from_scale_rotation_translation(
		Vec3::from(transform.scale),
		Quat::from_array(transform.rotation),
		Vec3::from(transform.translation),
	)
}

/// The indices of the morph targets named `target` on `node`'s mesh.
fn target_indices<'a>(
	asset: &'a Asset,
	node: usize,
	target: &'a str,
) -> impl Iterator<Item = usize> + 'a {
	asset.nodes[node]
		.mesh
		.into_iter()
		.flat_map(|mesh| asset.meshes[mesh].target_names.iter().enumerate())
		.filter(move |(_, name)| *name == target)
		.map(|(index, _)| index)
}

/// A node of the guest's scene.
pub(crate) struct Node {
	pub parent: Option<NodeId>,
	pub children: Vec<NodeId>,
	/// The part of the parent instance this node follows, after an attach.
	pub bone: Option<String>,
	/// Whether it joined its parent by [`Op::Attach`] rather than by
	/// [`Op::Spawn`]: an attached model prints as one figure with what it
	/// is attached to.
	pub attached: bool,
	pub transform: Transform,
	/// Where it is going, while it eases there.
	ease: Option<Ease>,
	pub visible: bool,
	pub instance: Option<Instance>,
	pub world: Mat4,
	/// Hidden itself or under a hidden node.
	pub hidden: bool,
	listed: Listed,
	/// The last [`World::update_transforms`] that found nothing stale at or
	/// above it.
	settled: u64,
}

/// Which of the scene's lists of what changed a node is in.
#[derive(Default)]
struct Listed {
	/// [`World::stirring`].
	stirs: bool,
	/// [`World::stale`].
	stale: bool,
	/// [`World::redraws`].
	redraw: bool,
}

impl Node {
	/// Whether this node would change if time moved.
	fn is_moving(&self) -> bool {
		self.ease.is_some() || self.instance.as_ref().is_some_and(Instance::is_moving)
	}

	/// Whether it shows a model that has yet to load.
	fn is_waiting(&self) -> bool {
		self.instance
			.as_ref()
			.is_some_and(|instance| instance.asset.is_none())
	}

	/// Sets off from where the node is towards `transform`, or puts it
	/// there at once.
	fn ease_to(&mut self, transform: Transform, seconds: f32, easing: Easing) {
		if seconds <= 0.0 {
			self.transform = transform;
			self.ease = None;

			return;
		}

		self.ease = Some(Ease {
			from: Motion::from_transform(&self.transform),
			to: transform,
			seconds,
			elapsed: 0.0,
			easing,
		});
	}
}

/// Where the camera is and how it projects.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Camera {
	Perspective {
		transform: Transform,
		fov_y: f32,
		near: f32,
		far: f32,
	},
	Matrices {
		view: Mat4,
		projection: Mat4,
	},
}

impl Default for Camera {
	fn default() -> Self {
		Self::Perspective {
			transform: Transform::from_translation(0.0, 1.0, 4.0),
			fov_y: 0.8,
			near: 0.05,
			far: 200.0,
		}
	}
}

impl Camera {
	/// The view and projection for a viewport of `aspect` (width over
	/// height), depth from 0 to 1.
	pub fn matrices(&self, aspect: f32) -> (Mat4, Mat4) {
		match *self {
			Self::Perspective {
				transform,
				fov_y,
				near,
				far,
			} => {
				let world = Mat4::from_scale_rotation_translation(
					Vec3::ONE,
					Quat::from_array(transform.rotation),
					Vec3::from(transform.translation),
				);
				(
					world.inverse(),
					glam::camera::rh::proj::directx::perspective(
						fov_y,
						aspect.max(1.0e-3),
						near,
						far,
					),
				)
			}
			Self::Matrices { view, projection } => (view, projection),
		}
	}
}

/// Scene-wide settings: lighting, backdrop, exposure, style, shadows, and post-processing.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Settings {
	pub light: Light,
	pub backdrop: Backdrop,
	pub exposure: f32,
	pub style: Style,
	pub post_process: PostProcessConfig,
	pub punctual_lights: Vec<PunctualLight>,
	pub shadows: ShadowConfig,
	pub environment_probe: Option<EnvironmentProbe>,
	pub sky: Option<Sky>,
}

impl Default for Settings {
	fn default() -> Self {
		Self {
			light: Light::default(),
			backdrop: Backdrop::Transparent,
			exposure: 1.0,
			style: Style::default(),
			post_process: PostProcessConfig::default(),
			punctual_lights: Vec::new(),
			shadows: ShadowConfig::default(),
			environment_probe: None,
			sky: None,
		}
	}
}

/// How the scene's assets stand.
enum Slot {
	Loading,
	Ready(Arc<Asset>),
	Failed,
}

/// A node that shows another model than it did.
struct Turned {
	node: NodeId,
	/// Whether the frame in which it began to is over.
	is_drawn: bool,
}

/// The most a [`World`] holds.
///
/// The default bounds a scene built by code the host does not trust, such as a
/// Wasm guest. A host that builds its own scene can raise them with
/// [`World::with_limits`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SceneLimits {
	/// The most nodes; later spawns are ignored.
	pub nodes: usize,
	/// The most assets referred to at once; later loads fail with
	/// [`Event::AssetFailed`].
	pub assets: usize,
}

impl Default for SceneLimits {
	fn default() -> Self {
		Self {
			nodes: MAX_NODES,
			assets: MAX_ASSETS,
		}
	}
}

/// A scene: what a guest's ops build, and what a renderer draws.
///
/// Feed it ops with [`World::apply`], move time forward with
/// [`World::advance`], and hand it the assets it asks for with
/// [`World::take_loads`] and [`World::asset_loaded`].
#[derive(Default)]
pub struct World {
	pub(crate) nodes: NodeMap<Node>,
	/// The nodes to advance: those that time moves, and those an op changed.
	/// The rest would come out as they are.
	stirring: Vec<NodeId>,
	/// The nodes whose matrices are out of date, with everything under them.
	stale: Vec<NodeId>,
	/// The nodes that something else stands in for since one of the last two
	/// frames.
	turned: Vec<Turned>,
	/// The models that belong on the GPU though nothing shows them.
	prepared: Vec<Weak<Asset>>,
	/// How often transforms were brought up to date.
	updates: u64,
	/// How many parents [`World::highest_stale`] has looked at.
	#[cfg(test)]
	climbed: u32,
	/// Room for walking down from a stale node.
	below: Vec<(NodeId, Mat4, bool)>,
	redraws: Redraws,
	/// How many nodes show a model that has yet to load.
	waiting: usize,
	assets: HashMap<AssetId, Slot>,
	loads: Vec<(AssetId, String)>,
	events: VecDeque<Event>,
	pub(crate) camera: Camera,
	pub(crate) settings: Settings,
	/// What light reaches each part of the place that the scene shows.
	pub(crate) light_probes: Option<Arc<LightProbes>>,
	limits: SceneLimits,
	aspect: f32,
	raycasts: usize,
	changed: bool,
	/// Whether the picture goes on changing though the scene doesn't.
	lingers: bool,
	/// Whether the next picture has nothing to do with the last one.
	cuts: bool,
	dropped_events: u64,
	/// Seconds the scene has advanced, the clock of the ink's boil.
	pub(crate) time: f64,
}

impl World {
	/// An empty scene with the default camera and light.
	pub fn new() -> Self {
		Self {
			aspect: 1.0,
			changed: true,
			lingers: false,
			..Self::default()
		}
	}

	/// An empty scene that holds up to `limits`, for a host building its own
	/// scene rather than one a guest asks for.
	#[must_use]
	pub fn with_limits(limits: SceneLimits) -> Self {
		Self {
			limits,
			..Self::new()
		}
	}

	/// Takes on what `probes` say about the light in each part of the scene, so
	/// that a [`Sky`](crate::Sky) lights what stands under a roof less, and ground in
	/// the sun lights what is above it. Without
	/// probes, or away from them, the sky is open. They do nothing without a sky,
	/// and in the toon and print styles.
	pub fn set_light_probes(&mut self, probes: Option<Arc<LightProbes>>) {
		self.light_probes = probes;
		self.changed = true;
	}

	/// The most this scene holds.
	#[must_use]
	pub fn limits(&self) -> SceneLimits {
		self.limits
	}

	/// Applies a batch of ops, sanitizing each first.
	pub fn apply(&mut self, ops: impl IntoIterator<Item = Op>) {
		self.raycasts = 0;

		for op in ops {
			// A raycast reads the scene without changing what it shows.
			self.changed |= !matches!(op, Op::Raycast { .. } | Op::RaycastScreen { .. });
			self.apply_one(op.sanitized());
		}
	}

	/// Asset loads the scene is waiting for, as `(id, path)`; the host reads
	/// each and answers with [`World::asset_loaded`].
	pub fn take_loads(&mut self) -> Vec<(AssetId, String)> {
		std::mem::take(&mut self.loads)
	}

	/// Hands the scene an asset it asked for, or why it failed.
	pub fn asset_loaded(&mut self, id: AssetId, result: Result<Arc<Asset>, String>) {
		if !matches!(self.assets.get(&id), Some(Slot::Loading)) {
			return;
		}

		match result {
			Ok(asset) => {
				let clips = asset.clip_names().map(str::to_owned).collect();
				self.bind_waiting(id, &asset);
				self.assets.insert(id, Slot::Ready(asset));
				self.push_event(Event::AssetLoaded { asset: id, clips });
			}
			Err(message) => {
				self.assets.insert(id, Slot::Failed);
				self.push_event(Event::AssetFailed { asset: id, message });
			}
		}

		self.changed = true;
	}

	/// Gives `asset` to the nodes that were spawned before it had loaded.
	fn bind_waiting(&mut self, id: AssetId, asset: &Arc<Asset>) {
		if self.waiting == 0 {
			return;
		}

		let mut bound = Vec::new();

		for (node, instance) in &mut self.nodes {
			if let Some(instance) = &mut instance.instance
				&& instance.asset_id == id
				&& instance.asset.is_none()
			{
				instance.bind(Arc::clone(asset));
				bound.push(*node);
			}
		}

		self.waiting -= bound.len();

		for node in bound {
			self.stir(node);
		}
	}

	/// Takes the events waiting for the guest, oldest first.
	pub fn take_events(&mut self) -> Vec<Event> {
		self.events.drain(..).collect()
	}

	/// Puts events back at the front of the queue, in order, for a guest
	/// that could not take them all at once.
	#[cfg(all(feature = "host", not(target_arch = "wasm32")))]
	pub(crate) fn requeue_events(&mut self, events: Vec<Event>) {
		for event in events.into_iter().rev() {
			self.events.push_front(event);
		}
	}

	/// Whether events are waiting.
	pub fn has_events(&self) -> bool {
		!self.events.is_empty()
	}

	/// What the scene asked to draw behind it.
	pub fn backdrop(&self) -> Backdrop {
		self.settings.backdrop
	}

	/// Whether the scene has point, spot, or area lights. Only
	/// [`RenderTier::Modern`](crate::RenderTier::Modern) draws them.
	#[must_use]
	pub fn has_punctual_lights(&self) -> bool {
		!self.settings.punctual_lights.is_empty()
	}

	/// How many events were dropped because the guest did not take them.
	pub fn dropped_events(&self) -> u64 {
		self.dropped_events
	}

	/// How many of the nodes that are shown have a model that is still loading.
	pub(crate) fn loading(&self) -> u32 {
		if self.waiting == 0 {
			return 0;
		}

		let is_loading = |instance: &Instance| {
			instance.asset.is_none()
				&& matches!(self.assets.get(&instance.asset_id), Some(Slot::Loading))
		};
		let shown = self.nodes.values().filter(|node| !node.hidden);
		shown
			.filter(|node| node.instance.as_ref().is_some_and(is_loading))
			.count() as u32
	}

	/// Whether the scene needs drawing again: it changed since the last
	/// [`World::advance`], or something in it is animating or easing.
	pub fn needs_frame(&self) -> bool {
		self.lingers || self.cuts || self.has_changed()
	}

	/// Has the renderer start its next picture without the ones before it, as
	/// `Renderer::cut` does. It is for a host that has the scene at hand and not
	/// what draws it.
	pub fn cut(&mut self) {
		self.cuts = true;
	}

	/// Whether the next picture is the first one after a cut, which counts once.
	#[cfg(feature = "renderer")]
	pub(crate) fn take_cut(&mut self) -> bool {
		std::mem::take(&mut self.cuts)
	}

	/// Whether it changed since the last [`World::advance`], or time moves something
	/// in it.
	pub(crate) fn has_changed(&self) -> bool {
		// Everything that time moves is stirring.
		self.changed
			|| self
				.stirring
				.iter()
				.any(|id| self.nodes.get(id).is_some_and(Node::is_moving))
	}

	/// Asks for another frame, though nothing in the scene changed.
	#[cfg(feature = "renderer")]
	pub(crate) fn ask_for_frame(&mut self) {
		self.changed = true;
	}

	/// Asks for another frame of a scene that looks the same, which does not count
	/// as a change.
	#[cfg(feature = "renderer")]
	pub(crate) fn linger(&mut self) {
		self.lingers = true;
	}

	/// How many nodes the scene has.
	pub fn node_count(&self) -> usize {
		self.nodes.len()
	}

	/// The aspect ratio (width over height) the camera projects for, which
	/// screen raycasts use. The renderer sets it from the view it draws.
	pub fn set_aspect(&mut self, aspect: f32) {
		if aspect.is_finite() && aspect > 0.0 {
			self.aspect = aspect;
		}
	}

	fn push_event(&mut self, event: Event) {
		if self.events.len() >= MAX_PENDING_EVENTS {
			self.events.pop_front();
			self.dropped_events += 1;
		}

		self.events.push_back(event);
	}

	/// The pose the host holds `node`'s model in, at rest until it says
	/// otherwise. Taking it asks for a frame.
	pub(crate) fn held_pose(&mut self, node: NodeId) -> Option<&mut Pose> {
		let instance = self.take_hold(node)?;
		let rest = instance.rest.as_ref()?;

		Some(instance.held.get_or_insert_with(|| rest.clone()))
	}

	/// The weights the host holds the morph targets of `node`'s model at, for
	/// it to change. Taking them asks for a frame.
	pub(crate) fn held_weights(&mut self, node: NodeId) -> Option<&mut [Option<f32>]> {
		let instance = self.take_hold(node)?;
		let rest = instance.rest.as_ref()?;
		let targets = rest.weights.iter().map(Vec::len).sum();
		instance.held_weights.resize(targets, None);

		Some(&mut instance.held_weights)
	}

	pub(crate) fn drop_held_pose(&mut self, node: NodeId) {
		self.let_go(node, |instance| instance.held.take().is_some());
	}

	pub(crate) fn drop_held_weights(&mut self, node: NodeId) {
		self.let_go(node, |instance| {
			let had = !instance.held_weights.is_empty();
			instance.held_weights.clear();
			had
		});
	}

	/// The model at `node`, once it has loaded, for the host to change by hand.
	/// It is worked out again in the next frame.
	fn take_hold(&mut self, node: NodeId) -> Option<&mut Instance> {
		self.nodes.get(&node)?.instance.as_ref()?.rest.as_ref()?;
		self.changed = true;
		self.stir(node);

		self.nodes.get_mut(&node)?.instance.as_mut()
	}

	/// Has `node` show `asset`, or the model it was spawned with again for
	/// `None`. Returns `false` when it has no model that has loaded.
	pub(crate) fn turn_into(&mut self, id: NodeId, asset: Option<&Arc<Asset>>) -> bool {
		let Some(node) = self.nodes.get_mut(&id) else {
			return false;
		};
		let root = node.world;
		let Some((instance, shown)) = node.instance.as_mut().and_then(|instance| {
			let shown = instance.asset.clone()?;
			Some((instance, shown))
		}) else {
			return false;
		};
		let own = instance.own.take().unwrap_or_else(|| Arc::clone(&shown));
		let asset = asset.unwrap_or(&own);
		instance.own = (!Arc::ptr_eq(asset, &own)).then(|| Arc::clone(&own));

		if !Arc::ptr_eq(asset, &shown) {
			instance.turn_into(asset, root);
			self.turned.retain(|turned| turned.node != id);
			self.turned.push(Turned {
				node: id,
				is_drawn: false,
			});
			self.changed = true;
			self.stir(id);
			self.redraw(id);
		}

		true
	}

	/// Asks for a copy of `asset` on the GPU, unless that was asked for already.
	pub(crate) fn prepare(&mut self, asset: &Arc<Asset>) {
		let known = |other: &Weak<Asset>| std::ptr::eq(other.as_ptr(), Arc::as_ptr(asset));

		if !self.prepared.iter().any(known) {
			self.prepared.push(Arc::downgrade(asset));
			self.changed = true;
		}
	}

	/// The models that were asked for since the last frame.
	#[cfg(feature = "renderer")]
	pub(crate) fn take_prepared(&mut self) -> impl Iterator<Item = Arc<Asset>> {
		self.prepared.drain(..).filter_map(|asset| asset.upgrade())
	}

	/// The nodes that show another model than in the last frame.
	pub(crate) fn turned(&self) -> impl Iterator<Item = (NodeId, &Arc<Asset>)> {
		self.turned.iter().filter_map(|turned| {
			let instance = self.nodes.get(&turned.node)?.instance.as_ref()?;
			Some((turned.node, instance.asset.as_ref()?))
		})
	}

	/// Forgets where the models were that something else has stood in for since
	/// the last frame but one.
	fn forget_turned(&mut self) {
		let nodes = &mut self.nodes;
		self.turned.retain_mut(|turned| {
			let is_over = std::mem::replace(&mut turned.is_drawn, true);

			if is_over
				&& let Some(node) = nodes.get_mut(&turned.node)
				&& let Some(instance) = &mut node.instance
			{
				instance.was = None;
			}

			!is_over
		});
	}

	/// Takes what the host held from the model at `node`. `take` says whether
	/// there was anything.
	fn let_go(&mut self, node: NodeId, take: impl FnOnce(&mut Instance) -> bool) {
		let shown = self.nodes.get_mut(&node);

		if let Some(instance) = shown.and_then(|node| node.instance.as_mut())
			&& take(instance)
		{
			self.changed = true;
			self.stir(node);
		}
	}

	/// Has the next [`World::advance`] work `id` out again.
	fn stir(&mut self, id: NodeId) {
		if let Some(node) = self.nodes.get_mut(&id)
			&& !std::mem::replace(&mut node.listed.stirs, true)
		{
			self.stirring.push(id);
		}

		self.spoil(id);
	}

	/// Has the next [`World::update_transforms`] place `id`, and everything
	/// under it, again.
	fn spoil(&mut self, id: NodeId) {
		if let Some(node) = self.nodes.get_mut(&id)
			&& !std::mem::replace(&mut node.listed.stale, true)
		{
			self.stale.push(id);
		}
	}

	/// Tells whoever draws the scene that `id` looks different.
	fn redraw(&mut self, id: NodeId) {
		if self.redraws.is_watched()
			&& let Some(node) = self.nodes.get_mut(&id)
			&& node.instance.is_some()
			&& !std::mem::replace(&mut node.listed.redraw, true)
		{
			self.redraws.push(id, self.nodes.len() * 2 + 1024);
		}
	}

	/// Puts the nodes that may look different since `viewer` last asked in
	/// `changed`, those that are gone included. Returns `false` when `viewer`
	/// has to look at every node instead.
	pub(crate) fn take_redraws(&mut self, viewer: &mut Viewer, changed: &mut Vec<NodeId>) -> bool {
		if !self.redraws.take(viewer, changed) {
			for node in self.nodes.values_mut() {
				node.listed.redraw = false;
			}

			return false;
		}

		for id in changed {
			if let Some(node) = self.nodes.get_mut(id) {
				node.listed.redraw = false;
			}
		}

		true
	}

	/// Whether `node` is `ancestor` or under it.
	fn is_within(&self, node: NodeId, ancestor: NodeId) -> bool {
		let mut current = Some(node);

		while let Some(id) = current {
			if id == ancestor {
				return true;
			}

			current = self.nodes.get(&id).and_then(|node| node.parent);
		}

		false
	}

	fn detach(&mut self, id: NodeId) {
		let parent = self.nodes.get(&id).and_then(|node| node.parent);

		if let Some(parent) = parent.and_then(|parent| self.nodes.get_mut(&parent)) {
			parent.children.retain(|child| *child != id);
		}
	}

	fn adopt(&mut self, id: NodeId, parent: Option<NodeId>, bone: Option<String>) {
		if let Some(node) = self.nodes.get_mut(&id) {
			node.parent = parent;
			node.bone = bone;
		}

		if let Some(parent) = parent.and_then(|parent| self.nodes.get_mut(&parent)) {
			parent.children.push(id);
		}
	}

	/// Queues an asset to load, or reports at once why it will not: a path
	/// outside the assets, or a scene that already refers to its most.
	fn load(&mut self, asset: AssetId, path: String) {
		if self.assets.contains_key(&asset) {
			return;
		}

		let refusal = if !is_safe_asset_path(&path) {
			Some(format!(
				"{path:?} is not a relative path inside the app's assets"
			))
		} else if self.assets.len() >= self.limits.assets {
			Some("the scene already refers to the most assets it may".to_owned())
		} else {
			None
		};

		if let Some(message) = refusal {
			self.push_event(Event::AssetFailed { asset, message });

			return;
		}

		self.assets.insert(asset, Slot::Loading);
		self.loads.push((asset, path));
	}

	fn spawn(&mut self, node: NodeId, asset: Option<AssetId>, parent: Option<NodeId>) {
		if self.nodes.contains_key(&node) || self.nodes.len() >= self.limits.nodes {
			return;
		}

		let instance = asset.map(|id| {
			let mut instance = Instance::new(id);
			if let Some(Slot::Ready(asset)) = self.assets.get(&id) {
				instance.bind(asset.clone());
			}

			instance
		});
		self.waiting += usize::from(instance.as_ref().is_some_and(|it| it.asset.is_none()));
		self.nodes.insert(
			node,
			Node {
				parent: None,
				children: Vec::new(),
				bone: None,
				attached: false,
				transform: Transform::IDENTITY,
				ease: None,
				visible: true,
				instance,
				world: Mat4::IDENTITY,
				hidden: false,
				listed: Listed::default(),
				settled: 0,
			},
		);
		let parent = parent.filter(|parent| self.nodes.contains_key(parent) && *parent != node);
		self.adopt(node, parent, None);
		self.stir(node);
		self.redraw(node);
	}

	fn remove(&mut self, id: NodeId) {
		if !self.nodes.contains_key(&id) {
			return;
		}

		self.detach(id);
		let mut stack = vec![id];

		while let Some(id) = stack.pop() {
			let Some(node) = self.nodes.remove(&id) else {
				continue;
			};
			self.waiting -= usize::from(node.is_waiting());
			stack.extend(node.children);

			if self.redraws.is_watched() {
				self.redraws.push(id, self.nodes.len() * 2 + 1024);
			}
		}
	}

	/// Applies one sanitized op. Ops for nodes that are gone do nothing.
	#[allow(clippy::too_many_lines)]
	fn apply_one(&mut self, op: Op) {
		match op {
			Op::LoadAsset { asset, path } => self.load(asset, path),
			Op::UnloadAsset { asset } => {
				self.assets.remove(&asset);
				self.loads.retain(|(id, _)| *id != asset);
			}
			Op::Spawn {
				node,
				asset,
				parent,
			} => self.spawn(node, asset, parent),
			Op::Remove { node } => self.remove(node),
			Op::SetTransform {
				node: id,
				transform,
			} => {
				if let Some(node) = self.nodes.get_mut(&id) {
					node.transform = transform;
					node.ease = None;
					self.spoil(id);
				}
			}
			Op::EaseTransform {
				node: id,
				transform,
				seconds,
				easing,
			} => {
				if let Some(node) = self.nodes.get_mut(&id) {
					node.ease_to(transform, seconds, easing);
					self.stir(id);
				}
			}
			Op::SetVisible { node: id, visible } => {
				if let Some(node) = self.nodes.get_mut(&id) {
					node.visible = visible;
					self.spoil(id);
				}
			}
			Op::SetPartVisible {
				node,
				part,
				visible,
			} => self.with_instance(node, |instance| instance.set_part_visible(part, visible)),
			Op::Play { node, play } => self.with_instance(node, |instance| instance.play(&play)),
			Op::Stop { node, fade } => self.with_instance(node, |instance| instance.stop(fade)),
			Op::SetMorphWeight {
				node,
				part,
				target,
				weight,
			} => self.with_instance(node, |instance| instance.set_morph(part, target, weight)),
			Op::SetPartOffset {
				node,
				part,
				offset,
				seconds,
			} => {
				self.with_instance(node, |instance| {
					instance.set_part_offset(part, &offset, seconds);
				});
			}
			Op::SetMaterial {
				node,
				part,
				material,
			} => self.with_instance(node, |instance| instance.set_material(part, &material)),
			Op::SetBlend { node, part, blend } => {
				self.with_instance(node, |instance| instance.set_blend(part, blend));
			}
			Op::SetWetness {
				node,
				part,
				wetness,
			} => self.with_instance(node, |instance| instance.set_wetness(part, wetness)),
			Op::SetStyle(style) => self.settings.style = style,
			Op::SetInk { node, part, ink } => {
				self.with_instance(node, |instance| instance.set_ink(part, ink));
			}
			Op::SetPrint {
				node,
				target,
				print,
			} => {
				self.with_instance(node, |instance| instance.set_print(target, print));
			}
			Op::SetShadow { node, cast } => {
				self.with_instance(node, |instance| instance.cast_shadow = cast);
			}
			Op::Attach { node, target, bone } => self.attach(node, target, bone),
			Op::SetCamera {
				transform,
				fov_y,
				near,
				far,
			} => {
				self.camera = Camera::Perspective {
					transform,
					fov_y,
					near,
					far,
				};
			}
			Op::SetCameraMatrices { view, projection } => {
				self.camera = Camera::Matrices {
					view: Mat4::from_cols_array(&view),
					projection: Mat4::from_cols_array(&projection),
				};
			}
			Op::SetLight(light) => self.settings.light = light,
			Op::SetBackdrop(backdrop) => self.settings.backdrop = backdrop,
			Op::SetExposure(exposure) => self.settings.exposure = exposure,
			Op::Raycast {
				request,
				origin,
				direction,
				max_distance,
			} => {
				let hits =
					self.limited_raycast(Vec3::from(origin), Vec3::from(direction), max_distance);
				self.push_event(Event::RaycastHits { request, hits });
			}
			Op::RaycastScreen { request, x, y } => {
				let hits = self.raycast_screen(x, y);
				self.push_event(Event::RaycastHits { request, hits });
			}
			Op::SetPostProcess(cfg) => self.settings.post_process = cfg,
			Op::SetPunctualLights(lights) => self.settings.punctual_lights = lights,
			Op::SetShadows(cfg) => self.settings.shadows = cfg,
			Op::SetEnvironmentProbe(probe) => self.settings.environment_probe = probe,
			Op::SetSky(sky) => self.settings.sky = sky,
		}
	}

	/// Runs `change` on the model instance at `node`, if there is one.
	fn with_instance(&mut self, node: NodeId, change: impl FnOnce(&mut Instance)) {
		if let Some(instance) = self
			.nodes
			.get_mut(&node)
			.and_then(|node| node.instance.as_mut())
		{
			change(instance);
			self.stir(node);
			self.redraw(node);
		}
	}

	/// Moves `node` under `target`'s part `bone`, unless that would put a
	/// node under itself.
	fn attach(&mut self, node: NodeId, target: NodeId, bone: String) {
		if node == target
			|| !self.nodes.contains_key(&node)
			|| !self.nodes.contains_key(&target)
			|| self.is_within(target, node)
		{
			return;
		}

		self.detach(node);
		self.adopt(node, Some(target), (!bone.is_empty()).then_some(bone));

		if let Some(node) = self.nodes.get_mut(&node) {
			node.attached = true;
		}

		self.spoil(node);
	}

	/// Casts a ray from the camera through a point of the view.
	fn raycast_screen(&mut self, x: f32, y: f32) -> Vec<Hit> {
		let (view, projection) = self.camera.matrices(self.aspect);
		let inverse = (projection * view).inverse();
		let ndc = Vec3::new(x * 2.0 - 1.0, 1.0 - y * 2.0, 0.0);
		let near = inverse.project_point3(ndc);
		let far = inverse.project_point3(ndc.with_z(1.0));

		match (far - near).try_normalize() {
			Some(direction) if near.is_finite() => {
				self.limited_raycast(near, direction, near.distance(far))
			}

			_ => Vec::new(),
		}
	}

	fn limited_raycast(&mut self, origin: Vec3, direction: Vec3, max_distance: f32) -> Vec<Hit> {
		self.raycasts += 1;

		if self.raycasts > MAX_RAYCASTS_PER_BATCH {
			return Vec::new();
		}

		// The ray needs the current pose, which the last advance computed;
		// bring transforms up to date for ops earlier in this batch.
		self.update_transforms();
		crate::raycast::raycast(self, origin, direction, max_distance)
	}

	/// Casts a ray against the scene in its last computed pose, nearest hit first.
	///
	/// Non-finite inputs, zero-length directions, or non-positive distances return
	/// an empty list. Call [`Self::advance`] after transform updates so node
	/// matrices reflect the latest pose.
	#[must_use]
	pub fn raycast(&self, origin: [f32; 3], direction: [f32; 3], max_distance: f32) -> Vec<Hit> {
		let origin = Vec3::from(origin);
		let Some(direction) = Vec3::from(direction).try_normalize() else {
			return Vec::new();
		};

		if !origin.is_finite() || !max_distance.is_finite() || max_distance <= 0.0 {
			return Vec::new();
		}

		crate::raycast::raycast(self, origin, direction, max_distance)
	}

	/// How much of the picture's height something takes that is `size` high, in
	/// `node`'s own units, and stands where `node` does. Zero when there is no
	/// such node.
	#[must_use]
	pub fn share_of_view(&self, node: NodeId, size: f32) -> f32 {
		self.share(node, size, |_| Vec3::ZERO)
	}

	/// How much of the picture's height a model at `node` takes that is `height`
	/// high, in its own units, as large as it is where it is closest to the
	/// camera: a face, for a camera in front of that. Zero when there is no such
	/// node.
	#[must_use]
	pub fn share_of_model(&self, node: NodeId, height: f32) -> f32 {
		self.share(node, height, |eye| {
			Vec3::Y * eye.y.clamp(0.0, height.max(0.0))
		})
	}

	/// [`Self::share_of_view`] for something at the point of the node that `at`
	/// gives for a camera at a point of the node.
	fn share(&self, node: NodeId, size: f32, at: impl FnOnce(Vec3) -> Vec3) -> f32 {
		let Some(node) = self.nodes.get(&node) else {
			return 0.0;
		};
		// One that moved is drawn there, and not where it was last.
		let place = match node.parent {
			None if node.listed.stale => local_matrix(&node.transform),
			_ => node.world,
		};
		let (view, projection) = self.camera.matrices(self.aspect);
		let to_view = view * place;
		let height = place.y_axis.truncate().length() * size;
		// A parallel projection shows everything as large as it is.
		let away = if projection.w_axis.w == 0.0 {
			let eye = to_view.inverse().w_axis.truncate();
			let eye = if eye.is_finite() { eye } else { Vec3::ZERO };
			to_view.transform_point3(at(eye)).length()
		} else {
			1.0
		};

		height * projection.y_axis.y.abs() / (2.0 * away.max(1.0e-3))
	}

	/// Moves time forward by `elapsed` seconds: advances every clip and
	/// brings every transform up to date. What stands still costs nothing.
	///
	/// It is a quarter of a second at most, for a display that was asleep.
	/// [`Self::catch_up`] knows no such limit.
	pub fn advance(&mut self, elapsed: f32) {
		self.catch_up(passing(elapsed.into()).min(LONGEST_ADVANCE));
	}

	/// Moves time forward by all of `elapsed` seconds, as [`Self::advance`] does
	/// by a few: for a game whose own clock says how much has gone by since the
	/// last picture.
	pub fn catch_up(&mut self, elapsed: f64) {
		let elapsed = passing(elapsed);
		self.forget_turned();
		let mut finished = Vec::new();
		let mut stirring = std::mem::take(&mut self.stirring);
		stirring.retain(|id| {
			let Some(node) = self.nodes.get_mut(id) else {
				return false;
			};

			// Removed and spawned again, a node can be listed twice.
			if !std::mem::take(&mut node.listed.stirs) {
				return false;
			}

			let was_moving = node.is_moving();

			if let Some(ease) = &mut node.ease {
				let (transform, arrived) = ease.advance(elapsed as f32);
				node.transform = transform;

				if arrived {
					node.ease = None;
				}
			}

			if let Some(instance) = &mut node.instance {
				for clip in instance.advance(elapsed) {
					finished.push(Event::AnimationFinished { node: *id, clip });
				}
			}

			// Once more after it stops, for the pose it comes to rest in.
			let goes_on = was_moving || node.is_moving();
			self.spoil(*id);
			goes_on
		});

		for id in &stirring {
			if let Some(node) = self.nodes.get_mut(id) {
				node.listed.stirs = true;
			}
		}

		self.stirring = stirring;
		finished.sort_by_key(|event| match event {
			Event::AnimationFinished { node, .. } => *node,
			_ => NodeId(0),
		});

		for event in finished {
			self.push_event(event);
		}

		self.update_transforms();
		self.time += elapsed;
		self.changed = false;
		self.lingers = false;
	}

	/// Says that the clip `node` was just told to play has been going on for
	/// `seconds` by the end of the next advance, however long that one is. It
	/// began part of the way there, or long before the scene heard of it. Does
	/// nothing to a clip that an advance has moved on already.
	pub fn backdate(&mut self, node: NodeId, seconds: f64) {
		let instance = self.nodes.get_mut(&node);
		let instance = instance.and_then(|node| node.instance.as_mut());

		if let Some(instance) = instance.filter(|instance| instance.has_begun) {
			instance.plays_for = seconds.is_finite().then_some(seconds.max(0.0));
		}
	}

	/// Recomputes the world matrices of the nodes and parts that are out of
	/// date, from the current transforms and poses.
	pub(crate) fn update_transforms(&mut self) {
		self.updates += 1;
		let mut stale = std::mem::take(&mut self.stale);

		for id in stale.drain(..) {
			if self.nodes.get(&id).is_some_and(|node| node.listed.stale) {
				let highest = self.highest_stale(id);
				self.place(highest);
			}
		}

		self.stale = stale;
	}

	/// The highest stale node at or above `id`.
	fn highest_stale(&mut self, id: NodeId) -> NodeId {
		let mut highest = id;
		let mut current = id;

		while let Some(parent) = self.nodes.get(&current).and_then(|node| node.parent) {
			let Some(node) = self.nodes.get(&parent) else {
				break;
			};

			#[cfg(test)]
			{
				self.climbed += 1;
			}

			if node.settled == self.updates {
				break;
			}

			if node.listed.stale {
				highest = parent;
			}

			current = parent;
		}

		// So that the next one under any of these stops here.
		let mut current = highest;

		while let Some(parent) = self.nodes.get(&current).and_then(|node| node.parent) {
			let Some(node) = self.nodes.get_mut(&parent) else {
				break;
			};

			if std::mem::replace(&mut node.settled, self.updates) == self.updates {
				break;
			}

			current = parent;
		}

		highest
	}

	/// What `child` is placed from: the part of its parent it follows, or the
	/// parent itself.
	fn base(&self, child: &Node) -> (Mat4, bool) {
		let Some(parent) = child.parent.and_then(|parent| self.nodes.get(&parent)) else {
			return (Mat4::IDENTITY, false);
		};
		let part = child.bone.as_deref().and_then(|bone| {
			let instance = parent.instance.as_ref()?;
			let part = instance.asset.as_ref()?.node_named(bone)?;
			let hidden = instance.hidden.get(part).copied().unwrap_or(false);
			Some((instance.world[part], hidden))
		});
		let (world, hidden) = part.unwrap_or((parent.world, false));
		(world, parent.hidden || hidden)
	}

	/// Computes the world matrices of `id` and of everything under it, from its
	/// parent's.
	fn place(&mut self, id: NodeId) {
		let mut below = std::mem::take(&mut self.below);

		if let Some(node) = self.nodes.get(&id) {
			let (world, hidden) = self.base(node);
			below.push((id, world, hidden));
		}

		while let Some((id, parent_world, parent_hidden)) = below.pop() {
			let Some(node) = self.nodes.get_mut(&id) else {
				continue;
			};
			node.world = parent_world * local_matrix(&node.transform);
			node.hidden = parent_hidden || !node.visible;
			node.listed.stale = false;

			if let Some(instance) = &mut node.instance {
				instance.update_world(node.world);
			}

			if let Some(node) = self.nodes.get(&id) {
				below.extend(node.children.iter().filter_map(|id| {
					let (world, hidden) = self.base(self.nodes.get(id)?);
					Some((*id, world, hidden))
				}));
			}

			self.redraw(id);
		}

		self.below = below;
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::asset::AssetNode;
	use crate::dice::Dice;

	/// A model whose `root` holds `body` and `head`, with `hat` on the head.
	fn figure() -> Arc<Asset> {
		let node = |name: &str, parent: Option<usize>, children: Vec<usize>| AssetNode {
			name: name.into(),
			parent,
			children,
			translation: Vec3::ZERO,
			rotation: Quat::IDENTITY,
			scale: Vec3::ONE,
			mesh: None,
			skin: None,
			weights: None,
		};
		let nodes = vec![
			node("root", None, vec![1, 2]),
			node("body", Some(0), Vec::new()),
			node("head", Some(0), vec![3]),
			node("hat", Some(2), Vec::new()),
		];
		let names = nodes
			.iter()
			.enumerate()
			.map(|(index, node)| (node.name.clone(), index))
			.collect();
		Arc::new(Asset {
			nodes,
			roots: vec![0],
			names,
			..Asset::default()
		})
	}

	fn lines(instance: &Instance) -> Vec<PartInk> {
		instance.overrides.iter().map(|part| part.ink).collect()
	}

	/// A scene with `count` nodes at its root.
	fn crowd(count: u32) -> World {
		let mut world = World::with_limits(SceneLimits {
			nodes: usize::MAX,
			assets: 0,
		});
		world.apply((0..count).map(|node| spawn_at_root(NodeId(node))));
		world
	}

	fn spawn_at_root(node: NodeId) -> Op {
		Op::Spawn {
			node,
			asset: None,
			parent: None,
		}
	}

	/// How long `count` removals take in one batch, at best.
	fn removal_time(count: u32) -> std::time::Duration {
		(0..5)
			.map(|_| {
				let mut world = crowd(count);
				let started = std::time::Instant::now();
				// The first node goes last, so every search is as long as it
				// can be.
				world.apply(
					(0..count)
						.rev()
						.map(|node| Op::Remove { node: NodeId(node) }),
				);
				let took = started.elapsed();
				assert_eq!(world.node_count(), 0);
				took
			})
			.min()
			.unwrap()
	}

	#[test]
	fn removing_eight_times_as_many_nodes_takes_about_eight_times_as_long() {
		let (few, many) = (removal_time(1_000), removal_time(8_000));
		let ratio = many.as_secs_f64() / few.as_secs_f64();
		assert!(
			ratio < 24.0,
			"{ratio:.1} times as long: {few:?} then {many:?}"
		);
	}

	/// What a host does by hand to the model at a node: holds its head to one
	/// side, gives it a face, or lets go of either.
	fn hold(scene: &mut World, held: Option<(NodeId, u32)>) {
		let Some((node, what)) = held else {
			return;
		};

		match what {
			0 => scene.release_model(node),
			1 => scene.release_shapes(node),
			2 | 3 => {
				scene.shape_model(node, [(1, what as f32 * 0.25)]);
			}
			aside => {
				let turned = crate::PartPose {
					translation: Vec3::X * aside as f32,
					rotation: Quat::IDENTITY,
					scale: Vec3::ONE,
				};
				scene.pose_model(node, [(2, turned)]);
			}
		}
	}

	/// The figure with a face, and one clip, which moves its head.
	fn nodding_figure() -> Arc<Asset> {
		let mut asset = Arc::unwrap_or_clone(figure());
		asset.meshes.push(crate::asset::Mesh {
			primitives: Vec::new(),
			target_names: ["smile", "blink"].map(str::to_owned).to_vec(),
			weights: vec![0.0; 2],
		});
		asset.nodes[2].mesh = Some(0);
		asset.clips.push(crate::asset::Clip {
			labels: Vec::new(),
			name: "nod".to_owned(),
			duration: 0.5,
			channels: vec![crate::asset::Channel {
				node: 2,
				path: crate::asset::ChannelPath::Translation,
				interpolation: crate::asset::Interpolation::Linear,
				times: vec![0.0, 0.5],
				values: vec![0.0, 0.0, 0.0, 0.0, 3.0, 0.0],
				width: 3,
			}],
		});
		Arc::new(asset)
	}

	impl Dice {
		fn node(&mut self) -> NodeId {
			NodeId(self.roll(12))
		}

		fn place(&mut self) -> Transform {
			Transform {
				translation: [0.0; 3].map(|_| self.roll(5) as f32),
				rotation: Quat::from_rotation_y(self.roll(6) as f32).to_array(),
				scale: [1.0 + self.roll(2) as f32; 3],
			}
		}

		/// Something a guest or a game may ask of a small scene.
		fn op(&mut self) -> Op {
			let node = self.node();
			let part = ["body", "head", "none"][self.roll(3) as usize].to_owned();
			let seconds = self.roll(3) as f32 * 0.1;

			match self.roll(17) {
				0..4 => Op::Spawn {
					node,
					asset: (self.roll(4) > 0).then_some(AssetId(self.roll(2))),
					parent: (self.roll(2) > 0).then(|| self.node()),
				},
				4 => Op::Remove { node },
				5 | 6 => Op::SetTransform {
					node,
					transform: self.place(),
				},
				7 | 8 => Op::EaseTransform {
					node,
					transform: self.place(),
					seconds,
					easing: Easing::Linear,
				},
				9 => Op::SetVisible {
					node,
					visible: self.roll(2) > 0,
				},
				10 => Op::Attach {
					node,
					target: self.node(),
					bone: part,
				},
				11 => Op::SetPartVisible {
					node,
					part,
					visible: self.roll(2) > 0,
				},
				12 => Op::SetPartOffset {
					node,
					part,
					offset: self.place(),
					seconds,
				},
				13 => {
					let play = Play::new("nod").fade(seconds);
					let plays = [play.clone(), play.once()];
					let play = plays[self.roll(2) as usize].clone();
					Op::Play { node, play }
				}
				14 => Op::Stop {
					node,
					fade: seconds,
				},
				15 => Op::SetMorphWeight {
					node,
					part: None,
					target: "smile".to_owned(),
					weight: self.roll(3) as f32 * 0.5,
				},
				_ => Op::SetShadow {
					node,
					cast: self.roll(2) > 0,
				},
			}
		}
	}

	/// All that a renderer reads of one node.
	fn looks(node: &Node) -> String {
		let instance = node.instance.as_ref().map(|instance| {
			(
				&instance.world,
				&instance.hidden,
				instance.pose.as_ref().map(|pose| &pose.weights),
				instance.asset.is_some(),
				instance.cast_shadow,
			)
		});
		format!("{} {} {instance:?}", node.world, node.hidden)
	}

	fn scene_looks(world: &World) -> BTreeMap<NodeId, String> {
		let nodes = world.nodes.iter();
		nodes.map(|(id, node)| (*id, looks(node))).collect()
	}

	/// A scene that follows what changes and one that works out everything in
	/// every frame, with a viewer of the first.
	struct Twins {
		follows: World,
		starts_over: World,
		viewer: Viewer,
		/// What the viewer heard of last.
		changed: Vec<NodeId>,
		/// How the first looked when the viewer last asked.
		seen: BTreeMap<NodeId, String>,
		/// How often the viewer has asked.
		asked: u32,
	}

	impl Twins {
		fn new(asset: &Arc<Asset>) -> Self {
			let [follows, starts_over] = [(); 2].map(|()| {
				let mut scene = World::new();
				scene.apply([0, 1].map(|asset| Op::LoadAsset {
					asset: AssetId(asset),
					path: "figure.glb".to_owned(),
				}));
				scene.asset_loaded(AssetId(0), Ok(Arc::clone(asset)));
				scene
			});

			Self {
				follows,
				starts_over,
				viewer: Viewer::default(),
				changed: Vec::new(),
				seen: BTreeMap::new(),
				asked: 0,
			}
		}

		fn for_each(&mut self, change: impl Fn(&mut World)) {
			change(&mut self.follows);
			change(&mut self.starts_over);
		}

		/// `moment` says when, should they differ.
		fn assert_same(&mut self, elapsed: f32, moment: &str) {
			let all: Vec<NodeId> = self.starts_over.nodes.keys().copied().collect();

			for id in all {
				self.starts_over.stir(id);
			}

			self.for_each(|scene| scene.advance(elapsed));
			let (follows, starts_over) = (&mut self.follows, &mut self.starts_over);
			assert_eq!(scene_looks(follows), scene_looks(starts_over), "{moment}");
			assert_eq!(follows.take_events(), starts_over.take_events(), "{moment}");
			let nodes = follows.nodes.values();
			let waiting = nodes.filter(|node| node.is_waiting()).count();
			assert_eq!(follows.waiting, waiting, "{moment}");
		}

		/// Has the viewer ask, who should hear of each node that looks different.
		fn assert_heard(&mut self, moment: &str) {
			let hears = self
				.follows
				.take_redraws(&mut self.viewer, &mut self.changed);
			assert_eq!(hears, self.asked > 0, "{moment}");
			self.asked += 1;
			let looks = scene_looks(&self.follows);
			let seen = std::mem::replace(&mut self.seen, looks);

			if !hears {
				return;
			}

			for (id, node) in &self.follows.nodes {
				let is_new = node.instance.is_some() && self.seen.get(id) != seen.get(id);
				assert!(
					!is_new || self.changed.contains(id),
					"{moment}: {id:?} changed unheard"
				);
			}
		}
	}

	fn follow_changes(seed: u64, asset: &Arc<Asset>) {
		let mut dice = Dice::new(seed);
		let mut twins = Twins::new(asset);

		for frame in 0..80 {
			let moment = format!("seed {seed}, frame {frame}");
			// Now and then nothing happens for a while.
			let most = if frame % 20 > 12 { 1 } else { 5 };
			let ops: Vec<Op> = (0..dice.roll(most)).map(|_| dice.op()).collect();
			let elapsed = dice.roll(3) as f32 * 0.05;
			// A host may pose or shape a model itself, in a call and not an op.
			let held = (dice.roll(8) == 0).then(|| (dice.node(), dice.roll(7)));
			twins.for_each(|scene| {
				scene.apply(ops.iter().cloned());
				hold(scene, held);
			});

			if frame == 30 {
				twins.for_each(|scene| scene.asset_loaded(AssetId(1), Ok(Arc::clone(asset))));
			}

			twins.assert_same(elapsed, &moment);

			// Not in every frame, so what it hears adds up.
			if dice.roll(3) > 0 {
				twins.assert_heard(&moment);
			}
		}

		assert!(twins.asked > 10);
	}

	#[test]
	fn following_changes_gives_what_starting_over_gives() {
		let asset = nodding_figure();

		for seed in 1..=60 {
			follow_changes(seed, &asset);
		}
	}

	#[test]
	fn a_scene_that_stands_still_is_left_alone() {
		let mut world = crowd(100);
		world.apply([Op::EaseTransform {
			node: NodeId(3),
			transform: Transform::from_translation(1.0, 0.0, 0.0),
			seconds: 0.1,
			easing: Easing::Linear,
		}]);
		assert!(world.needs_frame());
		world.advance(0.05);
		assert_eq!(world.stirring, [NodeId(3)]);
		assert!(world.needs_frame());
		world.advance(0.05);
		assert_eq!(world.stirring, [NodeId(3)], "it settles");
		assert!(!world.needs_frame());
		world.advance(0.05);
		assert!(world.stirring.is_empty());

		// A place is all that this changes, so there is nothing to advance.
		world.apply([Op::SetTransform {
			node: NodeId(5),
			transform: Transform::from_translation(2.0, 0.0, 0.0),
		}]);
		assert!(world.stirring.is_empty());
		assert_eq!(world.stale, [NodeId(5)]);
		world.advance(0.05);
		assert!(world.stale.is_empty());
		assert_eq!(world.nodes[&NodeId(5)].world.w_axis.x, 2.0);
	}

	/// Deep trees whose leaves all move climb to the top once, not once each.
	#[test]
	fn a_deep_tree_is_placed_in_one_pass() {
		const DEPTH: u32 = 2_000;
		let mut world = World::with_limits(SceneLimits {
			nodes: usize::MAX,
			assets: 0,
		});
		let node = |id: u32| NodeId(id);
		world.apply((0..DEPTH).map(|id| Op::Spawn {
			node: node(id),
			asset: None,
			parent: id.checked_sub(1).map(node),
		}));
		world.apply((0..DEPTH).map(|leaf| Op::Spawn {
			node: node(DEPTH + leaf),
			asset: None,
			parent: Some(node(DEPTH - 1)),
		}));
		world.advance(0.0);

		world.apply((0..DEPTH).map(|leaf| Op::SetTransform {
			node: node(DEPTH + leaf),
			transform: Transform::from_translation(1.0, 0.0, 0.0),
		}));
		world.climbed = 0;
		world.advance(0.0);
		assert_eq!(world.nodes[&node(2 * DEPTH - 1)].world.w_axis.x, 1.0);
		assert_eq!(world.climbed, 2 * DEPTH - 1);
	}

	#[test]
	fn lines_resolve_per_subtree_field_by_field() {
		let weight = |weight| PartInk {
			weight: Some(weight),
			color: None,
		};
		let red = [1.0, 0.0, 0.0];
		let mut instance = Instance::new(AssetId(1));
		// A line set before the asset loads applies once it has.
		instance.set_ink(None, weight(2.0));
		instance.bind(figure());
		instance.set_ink(
			Some("head".into()),
			PartInk {
				weight: None,
				color: Some(red),
			},
		);
		let red_line = |weight| PartInk {
			weight: Some(weight),
			color: Some(red),
		};
		// The head and the hat under it are red, and keep the whole
		// model's weight.
		assert_eq!(
			lines(&instance),
			[weight(2.0), weight(2.0), red_line(2.0), red_line(2.0)]
		);

		// A part set again moves to the end: the whole model's weight now
		// wins over the hat's.
		instance.set_ink(Some("hat".into()), weight(0.0));
		assert_eq!(lines(&instance)[3], red_line(0.0));
		instance.set_ink(None, weight(3.0));
		assert_eq!(
			lines(&instance),
			[weight(3.0), weight(3.0), red_line(3.0), red_line(3.0)]
		);

		// Setting a part to nothing returns it to what encloses it without
		// consuming a slot of `MAX_SETTINGS`, and a part the model lacks
		// changes nothing.
		let before = instance.inks.len();
		instance.set_ink(Some("head".into()), PartInk::default());
		assert_eq!(instance.inks.len(), before - 1);
		instance.set_ink(Some("tail".into()), weight(5.0));
		assert_eq!(lines(&instance), [weight(3.0); 4]);
	}

	#[test]
	fn print_overrides_resolve_part_over_material_over_all() {
		let mut asset = (*figure()).clone();
		asset.materials = vec![
			crate::asset::Material {
				name: "cloth.001".into(),
				..crate::asset::Material::default()
			},
			crate::asset::Material {
				name: "gold".into(),
				..crate::asset::Material::default()
			},
		];
		let asset = Arc::new(asset);

		let mut instance = Instance::new(AssetId(1));
		// Applied before asset load: takes effect when bound.
		instance.set_print(
			PrintTarget::All,
			PrintOverride {
				lit: Some([0.1, 0.1, 0.1]),
				spot: Some([0.9, 0.8, 0.2]),
				hatch_per_m: Some(40.0),
				..PrintOverride::default()
			},
		);
		instance.set_print(
			PrintTarget::Material("cloth".into()),
			PrintOverride {
				lit: Some([0.2, 0.3, 0.4]),
				shade: Some([0.1, 0.15, 0.2]),
				hatch_min: Some(0.24),
				..PrintOverride::default()
			},
		);
		instance.set_print(
			PrintTarget::Part("head".into()),
			PrintOverride {
				lit: Some([1.0, 0.9, 0.5]),
				mode: Some(PrintMode::Flat),
				..PrintOverride::default()
			},
		);
		instance.bind(asset);

		let resolve = |instance: &Instance, node: usize, material: usize| {
			let mut resolved = instance.print_by_material[material];
			resolved.overlay(&instance.print_by_node[node]);
			resolved
		};

		// body (node 1) with cloth.001 (material 0): Material("cloth") beats
		// All.
		let body_cloth = resolve(&instance, 1, 0);
		assert_eq!(body_cloth.lit, Some([0.2, 0.3, 0.4]));
		assert_eq!(body_cloth.shade, Some([0.1, 0.15, 0.2]));
		assert_eq!(body_cloth.spot, Some([0.9, 0.8, 0.2]));
		assert_eq!(body_cloth.hatch_min, Some(0.24));
		assert_eq!(body_cloth.hatch_per_m, Some(40.0));
		assert_eq!(body_cloth.mode, None);

		// body (node 1) with gold (material 1): inherits All.
		let body_gold = resolve(&instance, 1, 1);
		assert_eq!(body_gold.lit, Some([0.1, 0.1, 0.1]));
		assert_eq!(body_gold.shade, None);
		assert_eq!(body_gold.spot, Some([0.9, 0.8, 0.2]));

		// hat (node 3, child of head) with cloth.001 (material 0): Part beats
		// Material and All, while inheriting unspecified fields from
		// Material and All.
		let hat_cloth = resolve(&instance, 3, 0);
		assert_eq!(hat_cloth.lit, Some([1.0, 0.9, 0.5]));
		assert_eq!(hat_cloth.mode, Some(PrintMode::Flat));
		assert_eq!(hat_cloth.shade, Some([0.1, 0.15, 0.2]));
		assert_eq!(hat_cloth.spot, Some([0.9, 0.8, 0.2]));

		// Updating Material("cloth") after Part("head") still leaves Part
		// winning on head/hat.
		instance.set_print(
			PrintTarget::Material("cloth".into()),
			PrintOverride {
				lit: Some([0.5, 0.5, 0.5]),
				..PrintOverride::default()
			},
		);
		assert_eq!(resolve(&instance, 1, 0).lit, Some([0.5, 0.5, 0.5]));
		assert_eq!(resolve(&instance, 3, 0).lit, Some([1.0, 0.9, 0.5]));

		// Clearing Part("head") with default returns hat to Material("cloth").
		instance.set_print(PrintTarget::Part("head".into()), PrintOverride::default());
		assert_eq!(resolve(&instance, 3, 0).lit, Some([0.5, 0.5, 0.5]));
		assert_eq!(resolve(&instance, 3, 0).mode, None);
	}

	#[test]
	fn print_material_targets_match_an_exact_name_over_its_base_name() {
		let mut asset = (*figure()).clone();
		asset.materials = ["cloth.001", "cloth.002", "cloth"]
			.map(|name| crate::asset::Material {
				name: name.into(),
				..crate::asset::Material::default()
			})
			.to_vec();
		let mut instance = Instance::new(AssetId(1));
		instance.bind(Arc::new(asset));
		let print = |lit, hatch_min| PrintOverride {
			lit: Some(lit),
			hatch_min,
			..PrintOverride::default()
		};
		instance.set_print(
			PrintTarget::Material("cloth".into()),
			print([0.1; 3], Some(0.25)),
		);
		instance.set_print(
			PrintTarget::Material("cloth.001".into()),
			print([0.9; 3], None),
		);

		// The exact name wins where it is set, field by field, and the base
		// name fills in the rest and covers its other copies.
		let cloth_001 = instance.print_by_material[0];
		assert_eq!(cloth_001.lit, Some([0.9; 3]));
		assert_eq!(cloth_001.hatch_min, Some(0.25));
		assert_eq!(instance.print_by_material[1], print([0.1; 3], Some(0.25)));
		assert_eq!(instance.print_by_material[2], print([0.1; 3], Some(0.25)));
	}

	#[test]
	fn nodes_ease_to_a_transform() {
		let node = NodeId(1);
		let there = Transform::from_translation(4.0, 0.0, 0.0);
		let ease = |transform, seconds, easing| Op::EaseTransform {
			node,
			transform,
			seconds,
			easing,
		};
		let x = |world: &World| world.nodes[&node].transform.translation[0];
		let mut world = World::new();
		world.apply([Op::Spawn {
			node,
			asset: None,
			parent: None,
		}]);
		world.advance(0.0);
		assert!(!world.needs_frame());

		// Smoothstep: 5/32 of the way a quarter through, half way half
		// through, and exactly there at the end.
		world.apply([ease(there, 1.0, Easing::Smooth)]);
		world.advance(0.25);
		assert_eq!(x(&world), 4.0 * 5.0 / 32.0);
		assert!(world.needs_frame(), "it draws every frame of the way");
		world.advance(0.25);
		assert_eq!(x(&world), 2.0);
		world.advance(0.25);
		world.advance(0.25);

		assert_eq!(world.nodes[&node].transform, there);
		assert_eq!(world.nodes[&node].world.w_axis.x, 4.0);
		assert!(!world.needs_frame(), "and stops asking once there");

		// Another ease starts from wherever the last one has got to.
		world.apply([ease(Transform::IDENTITY, 1.0, Easing::Linear)]);
		world.advance(0.25);
		world.advance(0.25);
		assert_eq!(x(&world), 2.0);
		world.apply([ease(there, 1.0, Easing::Out)]);
		world.advance(0.25);
		world.advance(0.25);
		// 1 − (1 − ½)³ = 7/8 of the way from 2 to 4.
		assert_eq!(x(&world), 3.75);

		// A transform set outright stops it where it is set.
		world.apply([Op::SetTransform {
			node,
			transform: Transform::IDENTITY,
		}]);
		world.advance(0.25);
		assert_eq!(x(&world), 0.0);
		assert!(!world.needs_frame());

		// No time puts it there at once.
		world.apply([ease(there, 0.0, Easing::Smooth)]);
		world.advance(0.0);
		assert_eq!(world.nodes[&node].transform, there);
		assert!(!world.needs_frame());
	}

	#[test]
	fn a_scene_catches_up_with_all_the_time_that_went_by() {
		let node = NodeId(1);
		let mut world = World::new();
		world.apply([
			Op::Spawn {
				node,
				asset: None,
				parent: None,
			},
			Op::EaseTransform {
				node,
				transform: Transform::from_translation(4.0, 0.0, 0.0),
				seconds: 4.0,
				easing: Easing::Linear,
			},
		]);
		let x = |world: &World| world.nodes[&node].transform.translation[0];
		world.advance(2.0);
		assert_eq!(x(&world), 0.25, "a display that was asleep skips the rest");
		world.catch_up(2.0);
		assert_eq!(x(&world), 2.25);

		for nothing in [0.0, -1.0, f32::NAN, f32::INFINITY] {
			world.advance(nothing);
			world.catch_up(nothing.into());
			assert_eq!(x(&world), 2.25, "{nothing}");
		}
	}

	#[test]
	fn a_clip_can_have_begun_before_the_scene_heard_of_it() {
		let node = NodeId(1);
		let mut world = World::new();
		world.apply([
			Op::LoadAsset {
				asset: AssetId(0),
				path: "figure.glb".to_owned(),
			},
			Op::Spawn {
				node,
				asset: Some(AssetId(0)),
				parent: None,
			},
		]);
		world.asset_loaded(AssetId(0), Ok(nodding_figure()));
		let nod = Play::new("nod");
		let play = |play: &Play| Op::Play {
			node,
			play: play.clone(),
		};
		// The clip lifts the head by 6 metres a second, for half a second.
		let assert_at = |world: &World, seconds: f32| {
			let instance = world.nodes[&node].instance.as_ref().unwrap();
			let at = instance.pose.as_ref().unwrap().translation[2].y / 6.0;
			assert!((at - seconds).abs() < 1.0e-5, "{at} for {seconds}");
		};

		// Ten days of it, and it is as exact as at first.
		world.apply([play(&nod)]);
		world.backdate(node, 864_000.2);
		world.advance(0.05);
		assert_at(&world, 0.2);
		world.advance(0.05);
		assert_at(&world, 0.25);

		// It plays already, so there is no other beginning to it.
		world.backdate(node, 0.0);
		world.backdate(NodeId(7), 0.0);
		world.advance(0.05);
		assert_at(&world, 0.3);

		// A clip that fades in began half way to this picture. What it fades in
		// over went on all the way: 0.4 s, and three quarters of that.
		world.apply([play(&nod.clone().speed(0.0).fade(0.2))]);
		world.backdate(node, 0.05);
		world.advance(0.1);
		assert_at(&world, 0.3);

		// That is over with the picture it was for.
		world.apply([play(&nod)]);
		world.advance(0.1);
		assert_at(&world, 0.1);

		// What is no time is as if nobody had said anything.
		world.apply([play(&nod)]);
		world.backdate(node, f64::NAN);
		world.advance(0.1);
		assert_at(&world, 0.1);
		world.apply([play(&nod)]);
		world.backdate(node, -1.0);
		world.advance(0.1);
		assert_at(&world, 0.0);
	}

	#[test]
	fn nodes_ease_rotation_and_scale() {
		let node = NodeId(1);
		let target = Transform::IDENTITY
			.with_yaw(std::f32::consts::FRAC_PI_2)
			.with_scale(3.0);
		let mut world = World::new();
		world.apply([
			Op::Spawn {
				node,
				asset: None,
				parent: None,
			},
			Op::EaseTransform {
				node,
				transform: target,
				seconds: 1.0,
				easing: Easing::Linear,
			},
		]);
		world.advance(0.25);
		world.advance(0.25);
		let mid = world.nodes[&node].transform;
		let expected_rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);

		let actual_rot = Quat::from_array(mid.rotation);
		assert!(
			actual_rot.dot(expected_rot).abs() > 0.9999,
			"expected midpoint yaw 45 deg ({expected_rot:?}), got {actual_rot:?}"
		);

		for axis in 0..3 {
			assert!(
				(mid.scale[axis] - 2.0).abs() < 1.0e-5,
				"expected midpoint scale 2.0, got {:?}",
				mid.scale
			);
		}

		world.advance(0.25);
		world.advance(0.25);
		let end = world.nodes[&node].transform;
		assert!(
			Quat::from_array(end.rotation)
				.dot(Quat::from_array(target.rotation))
				.abs() > 0.99999,
			"expected final rotation {:?}, got {:?}",
			target.rotation,
			end.rotation
		);
		assert_eq!(end.scale, target.scale);
		assert!(!world.needs_frame());
	}
}
