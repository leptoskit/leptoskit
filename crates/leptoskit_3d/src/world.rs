//! The retained scene: the guest's nodes, the model instances among them,
//! their animation, the camera, and the light. It holds no GPU objects, so
//! it can be driven and tested without a device.

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;
use std::collections::VecDeque;
use std::sync::Arc;

use glam::Mat4;
use glam::Quat;
use glam::Vec3;

use crate::animation::Animator;
use crate::animation::Pose;
use crate::asset::Asset;
use crate::protocol::*;
use crate::sanitize::*;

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
	pub cast_shadow: bool,
	parts_visible: BTreeMap<String, bool>,
	materials: Vec<(Option<String>, MaterialOverride)>,
	blends: Vec<(Option<String>, Blend)>,
	inks: Vec<(Option<String>, PartInk)>,
	print_all: PrintOverride,
	print_materials: BTreeMap<String, PrintOverride>,
	print_parts: Vec<(String, PrintOverride)>,
	morphs: BTreeMap<(Option<String>, String), f32>,
	offsets: BTreeMap<String, PartOffset>,
	pending_play: Option<Play>,
	animator: Animator,
	rest: Option<Pose>,
	pub pose: Option<Pose>,
	/// The places the host holds the parts in, over any clip.
	held: Option<Pose>,
	/// The weights the host holds morph targets at, over any clip, part after
	/// part. Empty when it holds none.
	held_weights: Vec<Option<f32>>,
	/// Per asset node, once loaded.
	pub world: Vec<Mat4>,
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
			cast_shadow: true,
			parts_visible: BTreeMap::new(),
			materials: Vec::new(),
			blends: Vec::new(),
			inks: Vec::new(),
			print_all: PrintOverride::default(),
			print_materials: BTreeMap::new(),
			print_parts: Vec::new(),
			morphs: BTreeMap::new(),
			offsets: BTreeMap::new(),
			pending_play: None,
			animator: Animator::default(),
			rest: None,
			pose: None,
			held: None,
			held_weights: Vec::new(),
			world: Vec::new(),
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

		if self.offsets.len() >= MAX_SETTINGS && !self.offsets.contains_key(&part) {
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
		}
	}

	fn set_part_visible(&mut self, part: String, visible: bool) {
		if self.parts_visible.len() < MAX_SETTINGS || self.parts_visible.contains_key(&part) {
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
	fn advance(&mut self, elapsed: f32) -> Vec<String> {
		let (Some(asset), Some(rest), Some(pose)) = (&self.asset, &self.rest, &mut self.pose)
		else {
			return Vec::new();
		};
		let advance = self.animator.advance(asset, elapsed);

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
		self.apply_offsets(elapsed);

		finished
	}

	/// Computes every asset node's world matrix under `root`.
	fn update_world(&mut self, root: Mat4) {
		let (Some(asset), Some(pose)) = (&self.asset, &self.pose) else {
			return;
		};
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
}

impl Node {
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
	pub(crate) nodes: HashMap<NodeId, Node>,
	pub(crate) roots: Vec<NodeId>,
	/// Nodes that left the root in this batch and are still in `roots`. Taking
	/// each one out alone would search every root again.
	uprooted: HashSet<NodeId>,
	assets: HashMap<AssetId, Slot>,
	loads: Vec<(AssetId, String)>,
	events: VecDeque<Event>,
	pub(crate) camera: Camera,
	pub(crate) settings: Settings,
	limits: SceneLimits,
	aspect: f32,
	raycasts: usize,
	changed: bool,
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

		self.settle_roots();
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
				let waiting = self
					.nodes
					.values_mut()
					.filter_map(|node| node.instance.as_mut())
					.filter(|instance| instance.asset_id == id && instance.asset.is_none());

				for instance in waiting {
					instance.bind(asset.clone());
				}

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

	/// Whether the scene needs drawing again: it changed since the last
	/// [`World::advance`], or something in it is animating or easing.
	pub fn needs_frame(&self) -> bool {
		self.changed
			|| self.nodes.values().any(|node| {
				node.ease.is_some() || node.instance.as_ref().is_some_and(Instance::is_moving)
			})
	}

	/// Asks for another frame, though nothing in the scene changed.
	#[cfg(all(feature = "renderer", not(target_arch = "wasm32")))]
	pub(crate) fn ask_for_frame(&mut self) {
		self.changed = true;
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
		let instance = self.nodes.get_mut(&node)?.instance.as_mut()?;
		let rest = instance.rest.as_ref()?;
		self.changed = true;

		Some(instance.held.get_or_insert_with(|| rest.clone()))
	}

	/// The weights the host holds the morph targets of `node`'s model at, for
	/// it to change. Taking them asks for a frame.
	pub(crate) fn held_weights(&mut self, node: NodeId) -> Option<&mut [Option<f32>]> {
		let instance = self.nodes.get_mut(&node)?.instance.as_mut()?;
		let rest = instance.rest.as_ref()?;
		let targets = rest.weights.iter().map(Vec::len).sum();
		instance.held_weights.resize(targets, None);
		self.changed = true;

		Some(&mut instance.held_weights)
	}

	pub(crate) fn drop_held_weights(&mut self, node: NodeId) {
		if let Some(instance) = self.instance_mut(node)
			&& !instance.held_weights.is_empty()
		{
			instance.held_weights.clear();
			self.changed = true;
		}
	}

	pub(crate) fn drop_held_pose(&mut self, node: NodeId) {
		if let Some(instance) = self.instance_mut(node)
			&& instance.held.take().is_some()
		{
			self.changed = true;
		}
	}

	fn instance_mut(&mut self, node: NodeId) -> Option<&mut Instance> {
		self.nodes.get_mut(&node)?.instance.as_mut()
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

		match parent {
			Some(parent) => {
				if let Some(parent) = self.nodes.get_mut(&parent) {
					parent.children.retain(|child| *child != id);
				}
			}
			None => {
				self.uprooted.insert(id);
			}
		}
	}

	/// Takes the nodes that left the root out of `roots`, all at once.
	fn settle_roots(&mut self) {
		if !self.uprooted.is_empty() {
			self.roots.retain(|root| !self.uprooted.contains(root));
			self.uprooted.clear();
		}
	}

	fn adopt(&mut self, id: NodeId, parent: Option<NodeId>, bone: Option<String>) {
		if let Some(node) = self.nodes.get_mut(&id) {
			node.parent = parent;
			node.bone = bone;
		}

		if let Some(parent) = parent.and_then(|parent| self.nodes.get_mut(&parent)) {
			parent.children.push(id);
			return;
		}

		// A node removed and spawned again in one batch takes its place at the
		// end, not the one it left.
		if self.uprooted.contains(&id) {
			self.settle_roots();
		}

		self.roots.push(id);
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
			},
		);
		let parent = parent.filter(|parent| self.nodes.contains_key(parent) && *parent != node);
		self.adopt(node, parent, None);
	}

	fn remove(&mut self, id: NodeId) {
		if !self.nodes.contains_key(&id) {
			return;
		}

		self.detach(id);
		let mut stack = vec![id];

		while let Some(id) = stack.pop() {
			if let Some(node) = self.nodes.remove(&id) {
				stack.extend(node.children);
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
			Op::SetTransform { node, transform } => {
				if let Some(node) = self.nodes.get_mut(&node) {
					node.transform = transform;
					node.ease = None;
				}
			}
			Op::EaseTransform {
				node,
				transform,
				seconds,
				easing,
			} => {
				if let Some(node) = self.nodes.get_mut(&node) {
					node.ease_to(transform, seconds, easing);
				}
			}
			Op::SetVisible { node, visible } => {
				if let Some(node) = self.nodes.get_mut(&node) {
					node.visible = visible;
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
		if let Some(instance) = self.instance_mut(node) {
			change(instance);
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
		self.settle_roots();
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
	/// `node`'s own units, and stands where `node` did at the last
	/// [`Self::advance`]. Zero when there is no such node.
	#[must_use]
	pub fn share_of_view(&self, node: NodeId, size: f32) -> f32 {
		let Some(node) = self.nodes.get(&node) else {
			return 0.0;
		};
		let (view, projection) = self.camera.matrices(self.aspect);
		let height = node.world.y_axis.length() * size;
		// A parallel projection shows everything as large as it is.
		let away = if projection.w_axis.w == 0.0 {
			view.transform_point3(node.world.w_axis.truncate()).length()
		} else {
			1.0
		};

		height * projection.y_axis.y.abs() / (2.0 * away.max(1.0e-3))
	}

	/// Moves time forward by `elapsed` seconds: advances every clip and
	/// recomputes every transform.
	pub fn advance(&mut self, elapsed: f32) {
		let elapsed = if elapsed.is_finite() {
			elapsed.clamp(0.0, 0.25)
		} else {
			0.0
		};

		let mut finished = Vec::new();

		for (id, node) in &mut self.nodes {
			if let Some(ease) = &mut node.ease {
				let (transform, arrived) = ease.advance(elapsed);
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
		}

		finished.sort_by_key(|event| match event {
			Event::AnimationFinished { node, .. } => *node,
			_ => NodeId(0),
		});

		for event in finished {
			self.push_event(event);
		}

		self.update_transforms();
		self.time += f64::from(elapsed);
		self.changed = false;
	}

	/// Recomputes every node's and part's world matrix from the current
	/// transforms and poses.
	pub(crate) fn update_transforms(&mut self) {
		let mut stack: Vec<(NodeId, Mat4, bool)> = self
			.roots
			.iter()
			.rev()
			.map(|root| (*root, Mat4::IDENTITY, false))
			.collect();

		while let Some((id, parent_world, parent_hidden)) = stack.pop() {
			let Some(node) = self.nodes.get(&id) else {
				continue;
			};
			let local = Mat4::from_scale_rotation_translation(
				Vec3::from(node.transform.scale),
				Quat::from_array(node.transform.rotation),
				Vec3::from(node.transform.translation),
			);
			let world = parent_world * local;
			let hidden = parent_hidden || !node.visible;
			let children = node.children.clone();

			let node = self.nodes.get_mut(&id).expect("the node exists");
			node.world = world;
			node.hidden = hidden;

			if let Some(instance) = &mut node.instance {
				instance.update_world(world);
			}

			for child in children.into_iter().rev() {
				let bone = self
					.nodes
					.get(&child)
					.and_then(|child| child.bone.as_deref());
				let base = bone
					.and_then(|bone| {
						let instance = self.nodes.get(&id)?.instance.as_ref()?;
						let asset = instance.asset.as_ref()?;
						let part = asset.node_named(bone)?;
						let hidden = instance.hidden.get(part).copied().unwrap_or(false);
						Some((instance.world[part], hidden))
					})
					.unwrap_or((world, false));
				stack.push((child, base.0, hidden || base.1));
			}
		}
	}
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::asset::AssetNode;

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
				assert!(world.roots.is_empty());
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

	#[test]
	fn a_batch_that_removes_nodes_leaves_the_roots_as_one_at_a_time_would() {
		let batch = [
			Op::Remove { node: NodeId(1) },
			// The same node comes back, at the end.
			spawn_at_root(NodeId(1)),
			Op::Remove { node: NodeId(3) },
			// A node that leaves the root for another node.
			Op::Attach {
				node: NodeId(0),
				target: NodeId(4),
				bone: String::new(),
			},
			// A ray sees the scene as the batch has left it so far.
			Op::Raycast {
				request: RequestId(1),
				origin: [0.0, 5.0, 0.0],
				direction: [0.0, -1.0, 0.0],
				max_distance: 10.0,
			},
			Op::Remove { node: NodeId(1) },
			spawn_at_root(NodeId(1)),
			spawn_at_root(NodeId(9)),
		];
		let mut together = crowd(6);
		together.apply(batch.clone());
		let mut apart = crowd(6);

		for op in batch {
			apart.apply([op]);
		}

		assert_eq!(together.roots, apart.roots);
		assert_eq!(together.roots, [2, 4, 5, 1, 9].map(NodeId));
		assert_eq!(together.node_count(), apart.node_count());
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
