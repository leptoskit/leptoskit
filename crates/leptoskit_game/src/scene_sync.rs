//! Keeps a [`leptoskit_3d::World`] in step with the game [`World`].
//!
//! [`SceneSync`] owns one scene node per drawn entity for as long as the entity
//! is drawn. Each frame it looks at the entities that changed since the last,
//! compares how they should look with what it last sent, and sends only the
//! differences. The rest of a level costs nothing, and a playing animation is
//! never restarted.
//!
//! Nodes sit at the root of the scene in world space, whatever the entity's
//! [`Parent`](crate::Parent): reparenting is then only a new transform, and a
//! child outlives a parent that despawns.
//!
//! It touches no GPU, so it runs the same for every host and in tests.

use std::collections::BTreeMap;
use std::sync::Arc;

use glam::Mat4;
use glam::Vec3;
use leptoskit_3d::Asset;
use leptoskit_3d::AssetId;
use leptoskit_3d::Event;
use leptoskit_3d::Light;
use leptoskit_3d::LightProbes;
use leptoskit_3d::MAX_PUNCTUAL_LIGHTS;
use leptoskit_3d::MaterialOverride;
use leptoskit_3d::NodeId;
use leptoskit_3d::Op;
use leptoskit_3d::Play;
use leptoskit_3d::ProceduralMaterial;
use leptoskit_3d::PunctualLight;
use leptoskit_3d::SceneLimits;

use crate::Error;
use crate::camera_cut::CameraCut;
use crate::ecs::Changed;
use crate::ecs::Component;
use crate::ecs::Entity;
use crate::ecs::With;
use crate::ecs::Without;
use crate::ecs::hash::FastMap;
use crate::ecs::history::Seen;
use crate::ecs::history::for_each_new;
use crate::hierarchy::GlobalTransform;
use crate::hierarchy::Transform3d;
use crate::interpolate::Interpolation;
use crate::interpolate::Placement;
use crate::parts::HeldParts;
use crate::parts::Parts3d;
use crate::parts::Refused;
use crate::propagate::Family;
use crate::propagate::Roll;
use crate::raster::DrawList;
use crate::render3d::Animation3d;
use crate::render3d::Camera3d;
use crate::render3d::DirectionalLight3d;
use crate::render3d::LightProbes3d;
use crate::render3d::Mesh3d;
use crate::render3d::PointLight3d;
use crate::render3d::Render3dSettings;
use crate::render3d::SpotLight3d;
use crate::render3d::WorldUiQuad;
use crate::render3d::WorldUiStore;
use crate::world::Mesh;
use crate::world::Transform;
use crate::world::World;
use crate::world::WorldId;

const UNTINTED: [f32; 4] = [1.0; 4];

/// Paints a [`WorldUiQuad`]'s interface as straight RGBA, `width` by `height`.
pub(crate) type PaintPanel<'a> = &'a mut dyn FnMut(&DrawList, u32, u32) -> Vec<u8>;

/// Which component draws a node. An entity may have several.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum Source {
	/// [`Mesh3d`].
	Model,
	/// The quick-start [`Mesh`] cube.
	Cube,
	/// [`WorldUiQuad`].
	Panel,
}

/// A node in the scene, and what it was last told.
#[derive(Debug)]
struct Drawn {
	node: NodeId,
	/// Where the asset is in [`SceneSync::assets`].
	asset: usize,
	matrix: Mat4,
	tint: [f32; 4],
	visible: bool,
	play: Option<Play>,
	parts: HeldParts,
	/// The sync that last saw the entity.
	seen: u64,
}

impl Drawn {
	/// Stops the clip it plays, if any.
	fn stop(&mut self, ops: &mut Vec<Op>) {
		if let Some(play) = self.play.take() {
			ops.push(Op::Stop {
				node: self.node,
				fade: play.fade,
			});
		}
	}

	/// Puts back the parts of its model that a [`Parts3d`] changed.
	fn release_parts(&mut self, ops: &mut Vec<Op>) {
		self.parts.release(self.node, ops, |_| true);
	}
}

/// An asset the scene holds, and how many nodes show it.
#[derive(Debug)]
struct Loaded {
	id: AssetId,
	/// Held so no other asset can take its address while it is the key.
	asset: Arc<Asset>,
	users: usize,
}

/// How an entity should look this frame.
struct Look<'a> {
	asset: &'a Arc<Asset>,
	matrix: Mat4,
	tint: [f32; 4],
	visible: bool,
}

/// The settings, camera, and lights last sent.
#[derive(Debug, Default)]
struct Sent {
	settings: Option<Render3dSettings>,
	camera: Option<(Mat4, Camera3d)>,
	light: Option<Light>,
	punctual: Vec<PunctualLight>,
	probes: Option<Arc<LightProbes>>,
}

/// The retained link between a game world and a scene. One per scene.
#[derive(Debug, Default)]
pub struct SceneSync {
	/// The world `drawn` is from, and how much of it has been drawn.
	seen: Option<(WorldId, Seen)>,
	drawn: FastMap<(Entity, Source), Drawn>,
	/// The entities whose model is new to the scene.
	arrived: Vec<Entity>,
	/// What each [`Parts3d`] asks for that its model cannot do.
	refused: BTreeMap<Entity, Refused>,
	/// Scene nodes currently posed by [`crate::FractureGroup`]s.
	pub(crate) posed_part_groups: Vec<NodeId>,
	/// The entities drawn between two fixed steps in this sync, and in the one
	/// before it.
	gliding: Roll,
	glided: Roll,
	assets: FastMap<usize, Loaded>,
	/// Whether an asset may have lost its last user.
	idle_assets: bool,
	/// Unit boxes for [`Mesh`] cubes, by straight sRGB colour.
	cubes: FastMap<[u8; 4], Arc<Asset>>,
	sent: Sent,
	next_node: u32,
	next_asset: u32,
	syncs: u64,
	warned_lights: bool,
}

impl SceneSync {
	/// Creates an empty [`leptoskit_3d::World`] with game-scale node and asset
	/// limits suitable for syncing with [`Self::sync_world`].
	#[must_use]
	pub fn empty_scene() -> leptoskit_3d::World {
		Self::scene()
	}

	/// Brings `scene` up to date with `world` without custom UI panel painting
	/// (panels fall back to flat placeholders), posing any fractured multi-part
	/// groups in the same tick.
	pub fn sync_world(
		&mut self,
		world: &mut World,
		scene: &mut leptoskit_3d::World,
	) -> Result<(), Error> {
		self.sync(world, scene, &mut |_, width, height| {
			vec![0; (width * height * 4) as usize]
		})
	}

	/// Number of distinct [`leptoskit_3d::Asset`] handles currently loaded in
	/// the synced scene (instances sharing the same `Arc<Asset>` count once).
	#[must_use]
	pub fn loaded_asset_count(&self) -> usize {
		self.assets.len()
	}

	/// Number of drawn scene nodes currently maintained in the synced scene.
	#[must_use]
	pub fn drawn_node_count(&self) -> usize {
		self.drawn.len()
	}

	/// The scene node currently displaying `entity`'s [`Mesh3d`], if drawn.
	#[must_use]
	pub fn node_of(&self, entity: Entity) -> Option<NodeId> {
		self.model_node(entity)
	}

	/// An empty scene for a game. The default limits are for scenes a guest
	/// builds; a game is trusted with as many nodes and assets as it spawns.
	pub(crate) fn scene() -> leptoskit_3d::World {
		leptoskit_3d::World::with_limits(SceneLimits {
			nodes: usize::MAX,
			assets: usize::MAX,
		})
	}

	/// The node that shows `entity`'s [`Mesh3d`], once a sync has made it.
	pub(crate) fn model_node(&self, entity: Entity) -> Option<NodeId> {
		self.drawn
			.get(&(entity, Source::Model))
			.map(|drawn| drawn.node)
	}

	/// Brings `scene` up to date with `world`.
	pub(crate) fn sync(
		&mut self,
		world: &mut World,
		scene: &mut leptoskit_3d::World,
		paint: PaintPanel<'_>,
	) -> Result<(), Error> {
		let ops = self.changes(world, scene, paint);
		scene.apply(ops);
		crate::parts_bodies::pose_part_bodies(world, self, scene);

		for event in scene.take_events() {
			if let Event::AssetFailed { message, .. } = event {
				return Err(Error::Scene(message));
			}
		}

		match self.refused.first_key_value() {
			Some((&entity, refused)) => Err(Error::Part {
				entity,
				part: refused.part.clone(),
				why: refused.why,
			}),
			None => Ok(()),
		}
	}

	/// Works out the ops that bring `scene` up to date. Assets the ops refer to
	/// are loaded into `scene` already.
	fn changes(
		&mut self,
		world: &mut World,
		scene: &mut leptoskit_3d::World,
		paint: PaintPanel<'_>,
	) -> Vec<Op> {
		self.syncs += 1;
		let mut ops = Vec::new();
		paint_panels(world, paint);

		if world.remove_resource::<CameraCut>().is_some() {
			scene.cut();
		}

		let read = Seen::all(world);
		let world = &*world;
		let mut placement = Placement::new(world);
		self.sync_settings(world, &mut ops);
		self.sync_probes(world, scene);
		self.sync_camera(world, &mut placement, &mut ops);
		self.sync_lights(world, &mut placement, &mut ops);

		let seen = self
			.seen
			.filter(|(id, seen)| *id == world.id() && seen.losses(world).is_some())
			.map(|(_, seen)| seen);
		self.seen = Some((world.id(), read));

		self.arrived.clear();
		self.list_gliding(world);

		if let Some(seen) = seen {
			self.sync_lost(world, seen, &mut ops);
			self.sync_gliding(world, &mut placement, scene, &mut ops);
		}

		self.sync_models(world, seen, &mut placement, scene, &mut ops);
		self.sync_cubes(world, seen, &placement, scene, &mut ops);
		self.sync_panels(world, &mut placement, scene, &mut ops);

		if seen.is_none() {
			self.remove_unseen(&mut ops);
		}

		self.sync_beside(world, seen, Self::play, Drawn::stop, &mut ops);
		self.sync_parts(world, seen, &mut ops);

		if std::mem::take(&mut self.idle_assets) {
			self.unload_unused(&mut ops);
		}

		ops
	}

	/// Removes the nodes of entities that were despawned or lost what drew them,
	/// and lets go of what one had asked of its model and no longer does.
	fn sync_lost(&mut self, world: &World, seen: Seen, ops: &mut Vec<Op>) {
		for &entity in seen.losses(world).unwrap_or_default() {
			if !world.has_component::<Mesh3d>(entity) {
				self.undraw((entity, Source::Model), ops);
			}

			if !world.has_component::<Transform>(entity) || !world.has_component::<Mesh>(entity) {
				self.undraw((entity, Source::Cube), ops);
			}

			if !world.has_component::<WorldUiQuad>(entity) {
				self.undraw((entity, Source::Panel), ops);
			}

			let Some(drawn) = self.drawn.get_mut(&(entity, Source::Model)) else {
				continue;
			};

			if !world.has_component::<Animation3d>(entity) {
				drawn.stop(ops);
			}

			if !world.has_component::<Parts3d>(entity) {
				drawn.release_parts(ops);
			}
		}
	}

	/// Removes the node that `key` has, if it has one.
	fn undraw(&mut self, key: (Entity, Source), ops: &mut Vec<Op>) {
		if let Some(drawn) = self.drawn.remove(&key) {
			self.remove(&drawn, ops);
		}
	}

	/// Finds what is drawn between two fixed steps, with all that is under it.
	fn list_gliding(&mut self, world: &World) {
		std::mem::swap(&mut self.gliding, &mut self.glided);
		self.gliding.clear();

		if let Some(interpolation) = world.get::<Interpolation>() {
			for entity in interpolation.moving() {
				self.gliding.add(entity);
			}
		}

		if let Some(family) = world.get::<Family>() {
			family.add_descendants(&mut self.gliding);
		}
	}

	/// Moves what is gliding, which moves every frame, and settles what was
	/// until now.
	fn sync_gliding(
		&mut self,
		world: &World,
		placement: &mut Placement<'_>,
		scene: &mut leptoskit_3d::World,
		ops: &mut Vec<Op>,
	) {
		let rolls = [&mut self.gliding, &mut self.glided].map(std::mem::take);

		for &entity in rolls.iter().flat_map(Roll::as_slice) {
			if let Some(mesh) = world.get_component::<Mesh3d>(entity) {
				self.place_model(entity, mesh, placement, scene, ops);
			}

			if let Some(mesh) = world.get_component::<Mesh>(entity)
				&& let Some(local) = world.get_component::<Transform>(entity)
			{
				self.place_cube((entity, local, mesh), placement, scene, ops);
			}
		}

		[self.gliding, self.glided] = rolls;
	}

	/// Brings up to date the models that changed after `seen`, or all of them.
	fn sync_models(
		&mut self,
		world: &World,
		seen: Option<Seen>,
		placement: &mut Placement<'_>,
		scene: &mut leptoskit_3d::World,
		ops: &mut Vec<Op>,
	) {
		for_each_new::<Mesh3d, ()>(world, seen, |entity, mesh| {
			self.place_model(entity, mesh, placement, scene, ops);
		});

		let Some(seen) = seen else {
			return;
		};
		world.for_each_read_filtered::<(Entity, &Mesh3d), Changed<GlobalTransform>>(
			seen.tick(),
			|(entity, mesh)| {
				if !self.gliding.contains(entity) {
					self.place_model(entity, mesh, placement, scene, ops);
				}
			},
		);
		// Something above such an entity moves it, and leaves no mark on it.
		world.for_each_read_filtered::<(Entity, &Mesh3d), Without<GlobalTransform>>(
			0,
			|(entity, mesh)| self.place_model(entity, mesh, placement, scene, ops),
		);
	}

	fn place_model(
		&mut self,
		entity: Entity,
		mesh: &Mesh3d,
		placement: &mut Placement<'_>,
		scene: &mut leptoskit_3d::World,
		ops: &mut Vec<Op>,
	) {
		let look = Look {
			asset: &mesh.asset,
			matrix: placement.of(entity),
			tint: mesh.tint,
			visible: mesh.visible,
		};
		self.place((entity, Source::Model), &look, scene, ops);
	}

	/// Brings up to date the cubes that changed after `seen`, or all of them.
	fn sync_cubes(
		&mut self,
		world: &World,
		seen: Option<Seen>,
		placement: &Placement<'_>,
		scene: &mut leptoskit_3d::World,
		ops: &mut Vec<Op>,
	) {
		for_each_new::<Transform, With<Mesh>>(world, seen, |entity, local| {
			if let Some(mesh) = world.get_component::<Mesh>(entity) {
				self.place_cube((entity, local, mesh), placement, scene, ops);
			}
		});

		if seen.is_none() {
			return;
		}

		for_each_new::<Mesh, ()>(world, seen, |entity, mesh| {
			if let Some(local) = world.get_component::<Transform>(entity) {
				self.place_cube((entity, local, mesh), placement, scene, ops);
			}
		});
	}

	fn place_cube(
		&mut self,
		(entity, local, mesh): (Entity, &Transform, &Mesh),
		placement: &Placement<'_>,
		scene: &mut leptoskit_3d::World,
		ops: &mut Vec<Op>,
	) {
		let asset = self.cube(mesh.color);
		let look = Look {
			asset: &asset,
			matrix: Mat4::from_translation(placement.position(entity, local))
				* Mat4::from_scale(mesh.scale.into()),
			tint: UNTINTED,
			visible: true,
		};
		self.place((entity, Source::Cube), &look, scene, ops);
	}

	/// Brings every panel up to date. There are few, and what one shows changes
	/// without its entity changing.
	fn sync_panels(
		&mut self,
		world: &World,
		placement: &mut Placement<'_>,
		scene: &mut leptoskit_3d::World,
		ops: &mut Vec<Op>,
	) {
		let store = world.get::<WorldUiStore>();
		world.for_each_read::<(Entity, &WorldUiQuad)>(|(entity, quad)| {
			let key = (entity, Source::Panel);
			let asset = store
				.and_then(|store| store.get(quad.panel))
				.and_then(|panel| panel.asset(quad.unlit));

			let Some(asset) = asset else {
				self.undraw(key, ops);

				return;
			};
			let size = Vec3::new(quad.width, quad.height, 1.0);
			let look = Look {
				asset,
				matrix: placement.of(entity) * Mat4::from_scale(size),
				tint: UNTINTED,
				visible: quad.visible,
			};
			self.place(key, &look, scene, ops);
		});
	}

	/// Brings one entity's node up to date. An entity that starts hidden gets a
	/// node when it is first shown.
	fn place(
		&mut self,
		key: (Entity, Source),
		look: &Look<'_>,
		scene: &mut leptoskit_3d::World,
		ops: &mut Vec<Op>,
	) {
		let asset = Arc::as_ptr(look.asset) as usize;

		if let Some(drawn) = self.drawn.get_mut(&key)
			&& drawn.asset == asset
		{
			drawn.seen = self.syncs;
			let node = drawn.node;

			if drawn.matrix != look.matrix {
				drawn.matrix = look.matrix;
				ops.push(transform_op(node, look.matrix));
			}

			if drawn.tint != look.tint {
				drawn.tint = look.tint;
				ops.push(tint_op(node, look.tint));
			}

			if drawn.visible != look.visible {
				drawn.visible = look.visible;
				ops.push(Op::SetVisible {
					node,
					visible: look.visible,
				});
			}

			return;
		}

		// A node keeps the asset it was spawned with, so another model needs
		// another node.
		if let Some(replaced) = self.drawn.remove(&key) {
			self.remove(&replaced, ops);
		}

		if !look.visible {
			return;
		}

		let id = self.load(look.asset, scene);
		self.next_node += 1;
		let node = NodeId(self.next_node);
		ops.push(Op::Spawn {
			node,
			asset: Some(id),
			parent: None,
		});
		ops.push(transform_op(node, look.matrix));

		if look.tint != UNTINTED {
			ops.push(tint_op(node, look.tint));
		}

		self.drawn.insert(
			key,
			Drawn {
				node,
				asset,
				matrix: look.matrix,
				tint: look.tint,
				visible: true,
				play: None,
				parts: HeldParts::default(),
				seen: self.syncs,
			},
		);

		if key.1 == Source::Model {
			self.arrived.push(key.0);
		}
	}

	/// The scene's id for `asset`, counting one more node that shows it.
	fn load(&mut self, asset: &Arc<Asset>, scene: &mut leptoskit_3d::World) -> AssetId {
		let loaded = self
			.assets
			.entry(Arc::as_ptr(asset) as usize)
			.or_insert_with(|| {
				self.next_asset += 1;
				let id = AssetId(self.next_asset);
				// The scene asks its host for assets by path. This one is
				// already in memory, so the request is answered on the spot.
				scene.apply([Op::LoadAsset {
					asset: id,
					path: format!("game/{}.glb", id.0),
				}]);
				scene.take_loads();
				scene.asset_loaded(id, Ok(Arc::clone(asset)));
				Loaded {
					id,
					asset: Arc::clone(asset),
					users: 0,
				}
			});
		loaded.users += 1;
		loaded.id
	}

	fn remove(&mut self, drawn: &Drawn, ops: &mut Vec<Op>) {
		ops.push(Op::Remove { node: drawn.node });

		if let Some(loaded) = self.assets.get_mut(&drawn.asset) {
			loaded.users -= 1;
			self.idle_assets |= loaded.users == 0;
		}
	}

	/// Removes the nodes of entities that this sync, which looked at everything,
	/// did not see.
	fn remove_unseen(&mut self, ops: &mut Vec<Op>) {
		let now = self.syncs;
		let gone: Vec<Drawn> = self
			.drawn
			.extract_if(|_, drawn| drawn.seen != now)
			.map(|(_, drawn)| drawn)
			.collect();

		for drawn in &gone {
			self.remove(drawn, ops);
		}
	}

	/// Lets go of the assets no node shows. A game that keeps its own handle to
	/// one keeps the GPU's copy too, so showing it again uploads nothing.
	fn unload_unused(&mut self, ops: &mut Vec<Op>) {
		let before = self.assets.len();
		self.assets.retain(|_, loaded| {
			if loaded.users == 0 {
				ops.push(Op::UnloadAsset { asset: loaded.id });
			}

			loaded.users > 0
		});

		if self.assets.len() < before {
			let assets = &self.assets;
			self.cubes
				.retain(|_, cube| assets.contains_key(&(Arc::as_ptr(cube) as usize)));
		}
	}

	/// Has models `follow` every `C` beside them that changed after `seen` or
	/// whose model is new, or all of them. `let_go` is for a model that no
	/// longer has one.
	fn sync_beside<C: Component>(
		&mut self,
		world: &World,
		seen: Option<Seen>,
		follow: fn(&mut Self, Entity, &C, &mut Vec<Op>),
		let_go: fn(&mut Drawn, &mut Vec<Op>),
		ops: &mut Vec<Op>,
	) {
		for_each_new::<C, ()>(world, seen, |entity, beside| {
			follow(self, entity, beside, ops);
		});

		if seen.is_none() {
			let still = self
				.drawn
				.iter_mut()
				.filter(|((entity, _), _)| !world.has_component::<C>(*entity));
			still.for_each(|(_, drawn)| let_go(drawn, ops));

			return;
		}

		for index in 0..self.arrived.len() {
			let entity = self.arrived[index];

			if let Some(beside) = world.get_component::<C>(entity) {
				follow(self, entity, beside, ops);
			}
		}
	}

	/// Brings up to date the parts of models that have a [`Parts3d`], and asks
	/// again for what was refused last time.
	fn sync_parts(&mut self, world: &World, seen: Option<Seen>, ops: &mut Vec<Op>) {
		let refused = std::mem::take(&mut self.refused);
		self.sync_beside(world, seen, Self::change_parts, Drawn::release_parts, ops);

		for &entity in refused.keys() {
			if let Some(parts) = world.get_component::<Parts3d>(entity) {
				self.change_parts(entity, parts, ops);
			}
		}
	}

	fn change_parts(&mut self, entity: Entity, parts: &Parts3d, ops: &mut Vec<Op>) {
		let Some(drawn) = self.drawn.get_mut(&(entity, Source::Model)) else {
			return;
		};
		let asset = &self.assets[&drawn.asset].asset;

		if let Err(refused) = drawn.parts.follow(parts, drawn.node, asset, ops) {
			self.refused.insert(entity, refused);
		}
	}

	fn play(&mut self, entity: Entity, Animation3d(play): &Animation3d, ops: &mut Vec<Op>) {
		let Some(drawn) = self.drawn.get_mut(&(entity, Source::Model)) else {
			return;
		};

		if drawn.play.as_ref() != Some(play) {
			warn_missing_clip(self.assets.get(&drawn.asset), play);
			ops.push(Op::Play {
				node: drawn.node,
				play: play.clone(),
			});
			drawn.play = Some(play.clone());
		}
	}

	fn sync_settings(&mut self, world: &World, ops: &mut Vec<Op>) {
		let settings = world.get::<Render3dSettings>().cloned().unwrap_or_default();

		if self.sent.settings.as_ref() == Some(&settings) {
			return;
		}

		if self.sent.settings.as_ref().and_then(|sent| sent.sky) != settings.sky {
			ops.push(Op::SetSky(settings.sky));
		}

		ops.push(Op::SetBackdrop(settings.backdrop));
		ops.push(Op::SetExposure(settings.exposure));
		ops.push(Op::SetShadows(settings.shadows));
		ops.push(Op::SetPostProcess(settings.post_process));
		self.sent.settings = Some(settings);
	}

	/// Hands over the [`LightProbes3d`] with the lowest [`Entity`].
	fn sync_probes(&mut self, world: &World, scene: &mut leptoskit_3d::World) {
		let mut lowest: Option<Entity> = None;
		world.for_each_read::<(Entity, &LightProbes3d)>(|(entity, _)| {
			lowest = Some(lowest.map_or(entity, |lowest| lowest.min(entity)));
		});
		let probes = lowest
			.and_then(|entity| world.get_component::<LightProbes3d>(entity))
			.map(|LightProbes3d(probes)| probes);

		if self.sent.probes.as_ref().map(Arc::as_ptr) != probes.map(Arc::as_ptr) {
			self.sent.probes = probes.cloned();
			scene.set_light_probes(probes.cloned());
		}
	}

	/// Sends the active [`Camera3d`] with the lowest [`Entity`], or a camera
	/// looking down at the origin when there is none.
	fn sync_camera(&mut self, world: &World, placement: &mut Placement<'_>, ops: &mut Vec<Op>) {
		let mut active: Option<(Entity, Camera3d)> = None;
		world.for_each_read::<(Entity, &Camera3d)>(|(entity, camera)| {
			if camera.active && active.is_none_or(|(lowest, _)| entity < lowest) {
				active = Some((entity, *camera));
			}
		});
		let matrix = active.and_then(|(entity, _)| placement.find(entity));
		let camera = active.map_or_else(Camera3d::default, |(_, camera)| camera);
		let matrix = matrix.unwrap_or_else(|| {
			Transform3d::from_xyz(0.0, 2.5, 6.0)
				.looking_at(Vec3::ZERO, Vec3::Y)
				.to_matrix()
		});

		if self.sent.camera == Some((matrix, camera)) {
			return;
		}

		self.sent.camera = Some((matrix, camera));
		ops.push(Op::SetCamera {
			transform: GlobalTransform(matrix).to_3d_transform(),
			fov_y: camera.fov_y,
			near: camera.near,
			far: camera.far,
		});
	}

	/// Sends the [`DirectionalLight3d`] with the lowest [`Entity`], and every
	/// point and spot light.
	fn sync_lights(&mut self, world: &World, placement: &mut Placement<'_>, ops: &mut Vec<Op>) {
		let mut lowest: Option<(Entity, DirectionalLight3d)> = None;
		world.for_each_read::<(Entity, &DirectionalLight3d)>(|(entity, light)| {
			if lowest.is_none_or(|(lowest, _)| entity < lowest) {
				lowest = Some((entity, *light));
			}
		});
		let mut sun = lowest.map_or_else(DirectionalLight3d::default, |(_, light)| light);

		if let Some(matrix) = lowest.and_then(|(entity, _)| placement.find(entity)) {
			sun.direction = GlobalTransform(matrix).forward().to_array();
		}

		let light = Light {
			direction: sun.direction,
			color: sun.color,
			intensity: sun.intensity,
			ambient: sun.ambient,
			shadow: 0.0,
			..Light::default()
		};

		if self.sent.light != Some(light) {
			self.sent.light = Some(light);
			ops.push(Op::SetLight(light));
		}

		let mut punctual = Vec::with_capacity(self.sent.punctual.len());
		world.for_each_read::<(Entity, &PointLight3d)>(|(entity, light)| {
			punctual.push(PunctualLight::point(
				GlobalTransform(placement.of(entity))
					.translation()
					.to_array(),
				light.color,
				light.intensity,
				light.range,
			));
		});
		world.for_each_read::<(Entity, &SpotLight3d)>(|(entity, light)| {
			let (position, forward) = placement
				.find(entity)
				.map(GlobalTransform)
				.map_or((Vec3::ZERO, Vec3::NEG_Y), |global| {
					(global.translation(), global.forward())
				});
			punctual.push(
				PunctualLight::spot(
					position.to_array(),
					forward.to_array(),
					light.color,
					light.intensity,
					light.range,
					light.inner_cone,
					light.outer_cone,
				)
				.with_shadow(light.shadows),
			);
		});

		if punctual.len() > MAX_PUNCTUAL_LIGHTS && !self.warned_lights {
			self.warned_lights = true;
			log::warn!(
				target: leptoskit_log::target::GPU,
				"the scene has {} point and spot lights; only the first {MAX_PUNCTUAL_LIGHTS} light it",
				punctual.len()
			);
		}

		if self.sent.punctual != punctual {
			ops.push(Op::SetPunctualLights(punctual.clone()));
			self.sent.punctual = punctual;
		}
	}

	/// A unit box in `color`, straight sRGB.
	fn cube(&mut self, color: [u8; 4]) -> Arc<Asset> {
		let cube = self.cubes.entry(color).or_insert_with(|| {
			let [red, green, blue] = [color[0], color[1], color[2]].map(srgb_to_linear);
			Arc::new(Asset::box_mesh(
				[1.0, 1.0, 1.0],
				ProceduralMaterial::new()
					.base_color([red, green, blue, f32::from(color[3]) / 255.0])
					.roughness(0.55)
					.metallic(0.05),
			))
		});
		Arc::clone(cube)
	}
}

/// Repaints the visible panels whose interface changed.
fn paint_panels(world: &mut World, paint: PaintPanel<'_>) {
	let mut quads: Vec<WorldUiQuad> = Vec::new();
	world.for_each_read::<&WorldUiQuad>(|quad| {
		if quad.visible {
			quads.push(*quad);
		}
	});

	let Some(store) = world.get_mut::<WorldUiStore>() else {
		return;
	};

	for quad in quads {
		if let Some(panel) = store.get_mut(quad.panel) {
			panel.repaint(quad.unlit, &mut *paint);
		}
	}
}

/// A clip the model does not have plays nothing, which is hard to tell from a
/// clip that does not move.
fn warn_missing_clip(loaded: Option<&Loaded>, play: &Play) {
	let Some(loaded) = loaded else {
		return;
	};

	if !loaded.asset.clip_names().any(|name| name == play.clip) {
		log::warn!(
			target: leptoskit_log::target::GPU,
			"the model has no clip named {:?}; it has {:?}",
			play.clip,
			loaded.asset.clip_names().collect::<Vec<_>>()
		);
	}
}

fn srgb_to_linear(channel: u8) -> f32 {
	let channel = f32::from(channel) / 255.0;

	if channel <= 0.04045 {
		channel / 12.92
	} else {
		((channel + 0.055) / 1.055).powf(2.4)
	}
}

fn transform_op(node: NodeId, matrix: Mat4) -> Op {
	Op::SetTransform {
		node,
		transform: GlobalTransform(matrix).to_3d_transform(),
	}
}

fn tint_op(node: NodeId, tint: [f32; 4]) -> Op {
	Op::SetMaterial {
		node,
		part: None,
		material: MaterialOverride {
			color: Some(tint),
			..MaterialOverride::default()
		},
	}
}

#[cfg(test)]
mod tests {
	use leptoskit_native::components::Text;

	use super::*;
	use crate::dice::Dice;
	use crate::dice::change;
	use crate::ecs::Time;
	use crate::hierarchy::detach_parent;
	use crate::hierarchy::propagate_transforms;
	use crate::hierarchy::set_parent;
	use crate::parts::Part3d;
	use crate::parts::cart::cart;

	/// A game world, the scene it is synced to, and the link between them.
	struct Rig {
		world: World,
		scene: leptoskit_3d::World,
		sync: SceneSync,
		painted: usize,
	}

	impl Rig {
		/// A rig that has already sent its settings, camera, and light.
		fn new() -> Self {
			let mut rig = Self {
				world: World::new(),
				scene: SceneSync::scene(),
				sync: SceneSync::default(),
				painted: 0,
			};
			assert!(!rig.frame().is_empty());
			rig
		}

		/// Runs one frame and returns the ops it sent.
		fn frame(&mut self) -> Vec<Op> {
			propagate_transforms(&mut self.world);
			let painted = &mut self.painted;
			let ops =
				self.sync
					.changes(&mut self.world, &mut self.scene, &mut |_, width, height| {
						*painted += 1;
						vec![255; (width * height * 4) as usize]
					});
			self.scene.apply(ops.clone());
			self.scene.take_events();
			self.scene.advance(1.0 / 60.0);
			ops
		}

		/// The link that syncing the world to a new scene gives.
		fn started_over(&mut self) -> SceneSync {
			let mut fresh = Self {
				world: std::mem::take(&mut self.world),
				scene: SceneSync::scene(),
				sync: SceneSync::default(),
				painted: 0,
			};
			fresh.frame();
			self.world = fresh.world;
			fresh.sync
		}

		fn node(&self, entity: Entity) -> NodeId {
			self.sync.drawn[&(entity, Source::Model)].node
		}

		/// The node a ray straight down at `x` meets.
		fn under(&self, x: f32) -> Option<NodeId> {
			self.scene
				.raycast([x, 50.0, 0.0], [0.0, -1.0, 0.0], 100.0)
				.first()
				.map(|hit| hit.node)
		}
	}

	fn ball() -> Arc<Asset> {
		Arc::new(Asset::sphere(0.5, 8, 6, ProceduralMaterial::new()))
	}

	fn at(x: f32) -> Transform3d {
		Transform3d::from_xyz(x, 0.0, 0.0)
	}

	fn assert_near(actual: f32, expected: f32) {
		assert!(
			(actual - expected).abs() < 1.0e-4,
			"{actual} is not {expected}"
		);
	}

	#[test]
	fn an_entity_keeps_its_node_and_a_still_scene_sends_nothing() {
		let mut rig = Rig::new();
		let ball = ball();
		let first = rig.world.spawn((at(0.0), Mesh3d::new(Arc::clone(&ball))));
		let second = rig
			.world
			.spawn((at(4.0), Mesh3d::new(ball).with_tint([1.0, 0.0, 0.0, 1.0])));

		let ops = rig.frame();
		let spawned = ops
			.iter()
			.filter(|op| matches!(op, Op::Spawn { .. }))
			.count();
		assert_eq!(spawned, 2);
		assert_eq!(rig.scene.node_count(), 2);
		let nodes = (rig.node(first), rig.node(second));
		assert_eq!(rig.under(0.0), Some(nodes.0));
		assert_eq!(rig.under(4.0), Some(nodes.1));

		assert_eq!(rig.frame(), []);
		assert_eq!(rig.frame(), []);
		assert_eq!((rig.node(first), rig.node(second)), nodes);
	}

	#[test]
	fn only_what_changed_is_sent() {
		let mut rig = Rig::new();
		let ball = ball();
		let moves = rig.world.spawn((at(0.0), Mesh3d::new(Arc::clone(&ball))));
		let still = rig.world.spawn((at(4.0), Mesh3d::new(ball)));
		rig.frame();
		let node = rig.node(moves);

		*rig.world.get_component_mut::<Transform3d>(moves).unwrap() = at(8.0);
		assert_eq!(
			rig.frame(),
			[Op::SetTransform {
				node,
				transform: at(8.0).to_3d_transform(),
			}]
		);
		assert_eq!(rig.under(8.0), Some(node));
		assert_eq!(rig.under(0.0), None);

		let mesh = rig.world.get_component_mut::<Mesh3d>(moves).unwrap();
		mesh.tint = [0.0, 1.0, 0.0, 1.0];
		assert_eq!(rig.frame(), [tint_op(node, [0.0, 1.0, 0.0, 1.0])]);

		// Clearing a tint has to be said: the scene merges material changes.
		rig.world.get_component_mut::<Mesh3d>(moves).unwrap().tint = UNTINTED;
		assert_eq!(rig.frame(), [tint_op(node, UNTINTED)]);

		// Hiding keeps the node, so showing it again changes nothing else.
		for visible in [false, true] {
			rig.world
				.get_component_mut::<Mesh3d>(moves)
				.unwrap()
				.visible = visible;
			assert_eq!(rig.frame(), [Op::SetVisible { node, visible }]);
		}

		assert_eq!(rig.node(moves), node);
		assert_eq!(rig.under(4.0), Some(rig.node(still)));
	}

	#[test]
	fn parts_are_sent_only_when_they_change() {
		let mut rig = Rig::new();
		let cart = cart();
		let moved = Part3d::from_translation(Vec3::X);
		let parts = Parts3d::default()
			.with("lid", Part3d::HIDDEN)
			.with("handle", moved);
		let entity = rig
			.world
			.spawn((at(0.0), Mesh3d::new(Arc::clone(&cart)), parts));
		rig.world.spawn((at(4.0), Mesh3d::new(cart)));
		let node_of = |op: &Op| match op {
			Op::SetPartOffset { node, .. } | Op::SetPartVisible { node, .. } => Some(*node),
			_ => None,
		};
		let sent = |ops: &[Op]| ops.iter().filter_map(node_of).collect::<Vec<_>>();
		let ops = rig.frame();
		let node = rig.node(entity);
		assert_eq!(sent(&ops), [node; 2], "the cart without parts has none");
		assert_eq!(rig.frame(), []);

		let change = |rig: &mut Rig, change: fn(&mut Parts3d)| {
			change(rig.world.get_component_mut::<Parts3d>(entity).unwrap());
			let ops = rig.frame();
			assert_eq!(rig.frame(), []);
			assert_eq!(ops.len(), sent(&ops).len(), "{ops:?}");
			ops.len()
		};
		assert_eq!(
			change(&mut rig, |parts| parts.part("lid").visible = false),
			0
		);
		assert_eq!(
			change(&mut rig, |parts| parts.part("cart").visible = true),
			0
		);
		assert_eq!(
			change(&mut rig, |parts| *parts.part("lid") = Part3d::REST),
			1
		);
		let several = |parts: &mut Parts3d| {
			parts.part("lid").translation.y = 1.0;
			*parts.part("handle") = Part3d::HIDDEN;
		};
		assert_eq!(change(&mut rig, several), 3);
		assert_eq!(change(&mut rig, |parts| parts.0.clear()), 2);

		*rig.world.get_component_mut::<Transform3d>(entity).unwrap() = at(1.0);
		let ops = rig.frame();
		assert!(matches!(ops[..], [Op::SetTransform { .. }]), "{ops:?}");
	}

	#[test]
	fn another_model_replaces_the_node() {
		let mut rig = Rig::new();
		let entity = rig.world.spawn((at(0.0), Mesh3d::new(ball())));
		rig.frame();
		let old = rig.node(entity);

		rig.world.get_component_mut::<Mesh3d>(entity).unwrap().asset = ball();
		let ops = rig.frame();
		let new = rig.node(entity);

		assert_ne!(old, new);
		assert_eq!(ops[0], Op::Remove { node: old });
		assert_eq!(rig.scene.node_count(), 1);
		assert_eq!(rig.under(0.0), Some(new));
		assert_eq!(rig.sync.assets.len(), 1, "the old model is unloaded");
		assert!(
			ops.iter()
				.any(|op| matches!(op, Op::UnloadAsset { asset } if *asset == AssetId(1)))
		);
	}

	#[test]
	fn entities_that_stop_being_drawn_lose_their_nodes_and_models() {
		let mut rig = Rig::new();
		let (shared, own) = (ball(), ball());
		let despawned = rig.world.spawn((at(0.0), Mesh3d::new(Arc::clone(&shared))));
		let undressed = rig.world.spawn((at(2.0), Mesh3d::new(own)));
		let kept = rig.world.spawn((at(4.0), Mesh3d::new(shared)));
		rig.frame();
		let nodes = [rig.node(despawned), rig.node(undressed)];
		assert_eq!(rig.sync.assets.len(), 2);

		rig.world.despawn(despawned);
		rig.world.remove_component::<Mesh3d>(undressed);
		let ops = rig.frame();

		for node in nodes {
			assert!(ops.contains(&Op::Remove { node }));
		}
		assert_eq!(rig.scene.node_count(), 1);
		assert_eq!(rig.under(0.0), None);
		assert_eq!(rig.under(2.0), None);
		assert_eq!(rig.under(4.0), Some(rig.node(kept)));
		// The shared model still has a user; the other had none left.
		assert_eq!(rig.sync.assets.len(), 1);
		assert_eq!(rig.frame(), []);

		// An entity that takes over a despawned one's slot is a new entity.
		let reused = rig.world.spawn((at(0.0), Mesh3d::new(ball())));
		rig.frame();
		assert!(!nodes.contains(&rig.node(reused)));
	}

	#[test]
	fn reparenting_moves_the_node_it_already_has() {
		let mut rig = Rig::new();
		let ball = ball();
		let left = rig.world.spawn((at(-10.0), Mesh3d::new(Arc::clone(&ball))));
		let right = rig.world.spawn((at(10.0), Mesh3d::new(Arc::clone(&ball))));
		let child = rig
			.world
			.spawn((at(2.0), Mesh3d::new(ball), Animation3d(Play::new("idle"))));
		rig.frame();
		let node = rig.node(child);
		let moved = |x: f32| {
			vec![Op::SetTransform {
				node,
				transform: at(x).to_3d_transform(),
			}]
		};

		// Neither spawned again nor told to play again.
		assert!(set_parent(&mut rig.world, child, left));
		assert_eq!(rig.frame(), moved(-8.0));
		assert!(set_parent(&mut rig.world, child, right));
		assert_eq!(rig.frame(), moved(12.0));

		// Moving a parent moves its children's nodes.
		*rig.world.get_component_mut::<Transform3d>(right).unwrap() = at(20.0);
		assert_eq!(rig.frame().len(), 2);
		assert_eq!(rig.under(22.0), Some(node));

		detach_parent(&mut rig.world, child);
		assert_eq!(rig.frame(), moved(2.0));

		// A child outlives a parent that despawns.
		assert!(set_parent(&mut rig.world, child, left));
		rig.frame();
		rig.world.despawn(left);
		rig.frame();
		assert_eq!(rig.node(child), node);
		assert_eq!(rig.under(2.0), Some(node));
	}

	#[test]
	fn a_clip_is_sent_when_it_changes_and_stopped_when_it_goes() {
		let mut rig = Rig::new();
		let walk = Play::new("walk").fade(0.2);
		let entity = rig
			.world
			.spawn((at(0.0), Mesh3d::new(ball()), Animation3d(walk.clone())));
		let ops = rig.frame();
		let node = rig.node(entity);
		assert_eq!(ops.last(), Some(&Op::Play { node, play: walk }));
		assert_eq!(rig.frame(), []);

		let run = Play::new("run").fade(0.4);
		*rig.world.get_component_mut::<Animation3d>(entity).unwrap() = Animation3d(run.clone());
		assert_eq!(rig.frame(), [Op::Play { node, play: run }]);

		rig.world.remove_component::<Animation3d>(entity);
		assert_eq!(rig.frame(), [Op::Stop { node, fade: 0.4 }]);
		assert_eq!(rig.frame(), []);
	}

	#[test]
	fn an_entity_first_shown_later_is_spawned_then() {
		let mut rig = Rig::new();
		let mut mesh = Mesh3d::new(ball());
		mesh.visible = false;
		let entity = rig.world.spawn((at(0.0), mesh));
		assert_eq!(rig.frame(), []);
		assert_eq!(rig.scene.node_count(), 0);

		rig.world
			.get_component_mut::<Mesh3d>(entity)
			.unwrap()
			.visible = true;
		rig.frame();
		assert_eq!(rig.under(0.0), Some(rig.node(entity)));
	}

	#[test]
	fn settings_cameras_and_lights_are_sent_only_when_they_change() {
		let mut rig = Rig::new();
		let camera = rig.world.spawn((at(0.0), Camera3d::default()));
		let lamp = rig.world.spawn((at(1.0), PointLight3d::default()));
		assert_eq!(rig.frame().len(), 2);
		assert_eq!(rig.frame(), []);

		rig.world.insert(Render3dSettings {
			exposure: 2.0,
			..Render3dSettings::default()
		});
		assert!(rig.frame().contains(&Op::SetExposure(2.0)));
		assert_eq!(rig.frame(), []);

		*rig.world.get_component_mut::<Transform3d>(camera).unwrap() = at(3.0);
		assert!(matches!(
			rig.frame()[..],
			[Op::SetCamera { transform, .. }] if transform.translation == [3.0, 0.0, 0.0]
		));

		rig.world.despawn(lamp);
		assert_eq!(rig.frame(), [Op::SetPunctualLights(Vec::new())]);
	}

	#[test]
	fn cubes_follow_their_own_position_and_colour() {
		let mut rig = Rig::new();
		let _ = rig.world.cube("lantern").at(1.0, 0.0, 0.0).color("#e7b15a");
		rig.frame();
		assert!(rig.under(1.0).is_some());
		assert_eq!(rig.frame(), []);

		rig.world.position_mut("lantern").unwrap()[0] = 5.0;
		assert!(matches!(rig.frame()[..], [Op::SetTransform { .. }]));
		assert!(rig.under(5.0).is_some());

		// A colour is its own model; the last one is let go.
		let _ = rig.world.cube("lantern").color("#ffffff");
		rig.frame();
		assert_eq!(rig.sync.cubes.len(), 1);
		assert_eq!(rig.sync.assets.len(), 1);
	}

	#[test]
	fn a_panel_is_painted_when_its_interface_changes() {
		let mut rig = Rig::new();
		let panel = rig
			.world
			.get_or_insert_default::<WorldUiStore>()
			.create_panel(32, 16, Text("0"));
		for x in [0.0, 6.0] {
			rig.world.spawn((
				at(x).with_rotation(glam::Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2)),
				WorldUiQuad::new(panel, 2.0, 1.0),
			));
		}
		rig.frame();
		assert_eq!(rig.painted, 1, "two quads share one painting");
		assert!(rig.under(0.9).is_some());
		assert!(rig.under(1.1).is_none());
		assert!(rig.under(6.9).is_some());
		assert_eq!(rig.frame(), []);

		// More updates than a guest's scene may hold models: each one replaces
		// the last.
		for update in 1..=100 {
			rig.world
				.get_mut::<WorldUiStore>()
				.unwrap()
				.update_panel(panel, Text(update.to_string()));
			rig.frame();
		}
		assert_eq!(rig.painted, 101);
		assert_eq!(rig.sync.assets.len(), 1);
		assert_eq!(rig.scene.node_count(), 2);
	}

	/// A panel is pressed where the player sees it, which between two fixed
	/// steps is not where the simulation has it.
	#[test]
	fn a_moving_panel_is_hit_where_it_is_drawn() {
		use crate::ecs::GameApp;
		use crate::ecs::Stage;
		use crate::interpolate::Interpolation;
		use crate::render3d::raycast_world_ui;

		let mut app = GameApp::new().with_fixed_hz(10);
		app.insert_resource(Interpolation::default());
		let panel = app
			.world_mut()
			.get_or_insert_default::<WorldUiStore>()
			.create_panel(32, 32, Text("Lift"));
		let lift = app
			.world_mut()
			.spawn((at(0.0), WorldUiQuad::new(panel, 1.0, 1.0)));
		app.add_fn(Stage::FixedUpdate, "slide", move |world| {
			let place = world.get_component_mut::<Transform3d>(lift).unwrap();
			place.translation.x += 2.0;
		});
		// What a pointer at `x` is over, from in front of the panel.
		let over = |world: &mut World, x: f32| {
			raycast_world_ui(world, Vec3::new(x, 0.0, 5.0), Vec3::NEG_Z, false).is_some()
		};
		// Input is usually read in a frame's first stage, before its steps.
		app.insert_resource(Vec::<bool>::new());
		app.add_fn(Stage::PreUpdate, "point", move |world| {
			let seen = [over(world, 1.0), over(world, 2.0)];
			world.get_mut::<Vec<bool>>().unwrap().extend(seen);
		});
		app.update(0.1);
		app.update(0.05);

		propagate_transforms(app.world_mut());
		let drawn = Placement::new(app.world()).of(lift);
		assert!((drawn.w_axis.x - 1.0).abs() < 1.0e-4, "drawn at {drawn}");
		assert!(over(app.world_mut(), 1.0), "the panel is drawn here");
		assert!(!over(app.world_mut(), 2.0), "the panel is not drawn here");

		app.world_mut().get_mut::<Vec<bool>>().unwrap().clear();
		app.update(0.075);
		assert_eq!(
			*app.world().get::<Vec<bool>>().unwrap(),
			[true, false],
			"a frame that has yet to step points at the picture on the screen"
		);
	}

	/// Storage order changes when an unrelated component is added, and the
	/// picture must not.
	#[test]
	fn the_lowest_active_camera_draws_wherever_it_is_stored() {
		let mut rig = Rig::new();
		let first = rig.world.spawn((at(1.0), Camera3d::default()));
		let second = rig.world.spawn((at(2.0), Camera3d::default()));
		let seen_from = |rig: &Rig| rig.sync.sent.camera.unwrap().0.w_axis.x;
		rig.frame();
		assert_near(seen_from(&rig), 1.0);

		rig.world.insert_component(first, 7_u8);
		rig.frame();
		assert_near(seen_from(&rig), 1.0);

		rig.world
			.get_component_mut::<Camera3d>(first)
			.unwrap()
			.active = false;
		rig.frame();
		assert_near(seen_from(&rig), 2.0);

		// The slot is used again, by a camera that came later.
		rig.world.despawn(first);
		let _ = rig.world.spawn((at(3.0), Camera3d::default()));
		rig.frame();
		assert_near(seen_from(&rig), 2.0);
		rig.world.despawn(second);
		rig.frame();
		assert_near(seen_from(&rig), 3.0);
	}

	#[test]
	fn the_lowest_sun_shines_wherever_it_is_stored() {
		let mut rig = Rig::new();
		let sun = |intensity| DirectionalLight3d {
			intensity,
			..DirectionalLight3d::default()
		};
		let first = rig.world.spawn((sun(1.0),));
		let second = rig.world.spawn((sun(2.0),));
		let shines = |rig: &Rig| rig.sync.sent.light.unwrap().intensity;
		rig.frame();
		assert_near(shines(&rig), 1.0);

		// Stored after the second from now on, and before it again.
		for _ in 0..2 {
			rig.world.insert_component(first, 7_u8);
			rig.frame();
			assert_near(shines(&rig), 1.0);
			rig.world.remove_component::<u8>(first);
			rig.frame();
			assert_near(shines(&rig), 1.0);
		}

		// Its own entity turns it, and no other's does.
		let from_transform = |rig: &Rig| rig.sync.sent.light.unwrap().direction;
		rig.world.insert_component(second, Transform3d::IDENTITY);
		rig.frame();
		assert_eq!(from_transform(&rig), sun(1.0).direction);

		rig.world.despawn(first);
		rig.frame();
		assert_near(shines(&rig), 2.0);
		assert_eq!(from_transform(&rig), [0.0, 0.0, -1.0]);
	}

	/// Changes how something in `world` looks, in one of the ways a game can.
	fn restyle(world: &mut World, entities: &[Entity], models: &[Arc<Asset>], dice: &mut Dice) {
		let Some(entity) = dice.pick(entities) else {
			return;
		};

		match dice.roll(15) {
			0..4 => {
				let mut mesh = Mesh3d::new(Arc::clone(&models[dice.roll(models.len())]));
				mesh.visible = dice.roll(4) > 0;
				world.insert_component(entity, mesh);
			}
			4 => {
				world.remove_component::<Mesh3d>(entity);
			}
			5 => repaint(world, entity, dice),
			6 => {
				world.insert_component(
					entity,
					Mesh {
						color: [dice.roll(3) as u8, 0, 0, 255],
						scale: [1.0; 3],
					},
				);
			}
			7 => {
				world.remove_component::<Mesh>(entity);
			}
			8 | 9 => {
				let clip = ["walk", "run"][dice.roll(2)];
				world.insert_component(entity, Animation3d(Play::new(clip)));
			}
			10 => {
				world.remove_component::<Animation3d>(entity);
			}
			11 | 12 => move_part(world, entity, dice),
			13 => {
				world.remove_component::<Parts3d>(entity);
			}
			_ => lift(world, entity, dice),
		}
	}

	fn repaint(world: &mut World, entity: Entity, dice: &mut Dice) {
		if let Some(mesh) = world.get_component_mut::<Mesh3d>(entity) {
			mesh.visible = !mesh.visible;
			mesh.tint[0] = dice.roll(3) as f32 * 0.5;
		}
	}

	/// Moves or hides a part that only some of the models have.
	fn move_part(world: &mut World, entity: Entity, dice: &mut Dice) {
		let part = Part3d {
			visible: dice.roll(3) > 0,
			..Part3d::from_translation(Vec3::X * dice.roll(3) as f32)
		};
		let name = ["cart", "lid"][dice.roll(2)];

		match world.get_component_mut::<Parts3d>(entity) {
			Some(parts) => *parts.part(name) = part,
			None => {
				world.insert_component(entity, Parts3d::default().with(name, part));
			}
		}
	}

	fn lift(world: &mut World, entity: Entity, dice: &mut Dice) {
		if let Some(local) = world.get_component_mut::<Transform>(entity) {
			local.position[1] = dice.roll(9) as f32;
		}
	}

	/// What the scene shows of each entity.
	fn shown(sync: &SceneSync) -> Vec<String> {
		let shown = sync.drawn.iter().filter(|(_, drawn)| drawn.visible);
		let mut shown: Vec<String> = shown
			.map(|((entity, source), drawn)| {
				let Drawn {
					asset,
					matrix,
					tint,
					play,
					parts,
					..
				} = drawn;
				// A cube's model is made anew for each scene.
				let asset = match source {
					Source::Cube => sync.cubes.iter().find_map(|(color, cube)| {
						(Arc::as_ptr(cube) as usize == *asset).then(|| format!("{color:?}"))
					}),
					_ => Some(format!("{asset}")),
				};
				format!("{entity} {source:?} {asset:?} {matrix} {tint:?} {play:?} {parts:?}")
			})
			.collect();
		shown.sort_unstable();
		shown
	}

	/// A frame of a game that changes things before, in and after a step.
	fn play(world: &mut World, entities: &mut Vec<Entity>, models: &[Arc<Asset>], dice: &mut Dice) {
		let mut change_a_few = |world: &mut World, dice: &mut Dice| {
			for _ in 0..dice.roll(4) {
				change(world, entities, dice);
				restyle(world, entities, models, dice);
			}
		};
		change_a_few(world, dice);

		if dice.roll(3) > 0 {
			Interpolation::before_step(world);
			change_a_few(world, dice);
			Interpolation::after_step(world);
		}

		world.get_mut::<Time>().unwrap().alpha = dice.roll(5) as f32 / 5.0;
		Interpolation::after_steps(world);

		if dice.roll(3) == 0 {
			change_a_few(world, dice);
		}
	}

	fn follow_changes(seed: u64, models: &[Arc<Asset>]) {
		let mut dice = Dice::new(seed);
		let mut rig = Rig::new();
		rig.world.insert(Interpolation::default());
		rig.world.insert(Time::default());
		let mut entities = Vec::new();

		for frame in 0..80 {
			play(&mut rig.world, &mut entities, models, &mut dice);
			rig.frame();
			let expected = shown(&rig.started_over());
			assert_eq!(shown(&rig.sync), expected, "seed {seed}, frame {frame}");

			let drawn = rig.sync.drawn.len();
			let mut users = rig.sync.assets.values().map(|asset| asset.users);
			assert_eq!(rig.scene.node_count(), drawn);
			assert_eq!(users.clone().sum::<usize>(), drawn);
			assert!(users.all(|users| users > 0));
		}
	}

	#[test]
	fn following_changes_shows_what_starting_over_shows() {
		let models = [ball(), cart(), cart()];

		for seed in 0..30 {
			follow_changes(seed, &models);
		}
	}

	#[test]
	fn another_world_takes_the_place_of_the_last() {
		let mut rig = Rig::new();
		let ball = ball();
		let old = rig.world.spawn((at(0.0), Mesh3d::new(Arc::clone(&ball))));
		rig.frame();

		let mut next = World::new();
		let new = next.spawn((at(3.0), Mesh3d::new(ball)));
		assert_eq!(old, new, "the worlds count alike");
		next.spawn((at(5.0),));
		rig.world = next;
		rig.frame();
		assert_eq!(rig.scene.node_count(), 1);
		assert_eq!(rig.under(3.0), Some(rig.node(new)));

		rig.world = World::new();
		rig.frame();
		assert_eq!(rig.scene.node_count(), 0);
	}

	#[test]
	fn a_scene_survives_more_losses_than_are_remembered() {
		let mut rig = Rig::new();
		let ball = ball();
		let gone = rig.world.spawn((at(0.0), Mesh3d::new(Arc::clone(&ball))));
		let kept = rig.world.spawn((at(3.0), Mesh3d::new(ball)));
		rig.frame();
		let node = rig.node(kept);

		rig.world.despawn(gone);

		for _ in 0..5000 {
			let spark = rig.world.spawn((at(0.0),));
			rig.world.despawn(spark);
		}

		assert_eq!(rig.frame().len(), 1);
		assert_eq!(rig.scene.node_count(), 1);
		assert_eq!(rig.node(kept), node);
	}

	#[test]
	fn a_game_may_draw_more_than_a_guest() {
		let mut rig = Rig::new();
		let shared = ball();
		for index in 0..leptoskit_3d::MAX_NODES + 10 {
			// More models than a guest may load, too.
			let asset = if index <= leptoskit_3d::MAX_ASSETS {
				ball()
			} else {
				Arc::clone(&shared)
			};
			rig.world.spawn((at(index as f32), Mesh3d::new(asset)));
		}
		rig.frame();
		assert_eq!(rig.scene.node_count(), leptoskit_3d::MAX_NODES + 10);
		assert_eq!(rig.sync.assets.len(), leptoskit_3d::MAX_ASSETS + 2);
	}
}
