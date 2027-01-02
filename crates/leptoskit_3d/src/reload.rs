//! Models whose meshes leave memory once they are on the GPU.
//!
//! What a frame needs of a model on the CPU is its parts, its clips, and its
//! materials. The arrays of its meshes only go to the GPU, once for each device. After
//! that they are for whoever casts a ray at it, or works out the light around it. A
//! model that can be loaded again does not have to keep them for that.

use std::ops::Deref;
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::MutexGuard;
use std::sync::PoisonError;
use std::sync::Weak;

use xxhash_rust::xxh3::Xxh3;

use crate::asset::Asset;
use crate::asset::Image;
use crate::asset::InkVertex;
use crate::asset::Mesh;
use crate::asset::Primitive;
use crate::asset::SkinVertex;
use crate::asset::SkinVertex8;
use crate::asset::Vertex;
use crate::gltf::LoadError;
use crate::image::ImageKey;
use crate::image::ImageLoader;

type Load = dyn Fn() -> Result<Asset, LoadError> + Send + Sync;

/// The reloadable payload currently kept in memory until the next GPU upload finishes.
struct Held {
	arrays: Arc<Asset>,
	images: Vec<(ImageKey, Arc<Image>)>,
}

/// Where the arrays of a model are, which has none itself.
pub(crate) struct Elsewhere {
	load: Box<Load>,
	/// Tells these arrays from those of another model, such as a later version of the
	/// same file.
	hash: u128,
	sizes: Sizes,
	/// They, while they are in memory: mesh arrays and any reloaded embedded images.
	held: Mutex<Option<Held>>,
}

/// How many of each thing a model has.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct Sizes {
	pub vertices: usize,
	pub skin_vertices: usize,
	pub skin_vertices_8: usize,
	pub ink_vertices: usize,
	pub knockout_vertices: usize,
	pub indices: usize,
}

/// A model with the arrays of its meshes.
#[derive(Clone)]
pub(crate) enum Whole<'a> {
	/// It keeps them.
	Kept(&'a Asset),
	/// They are in memory for now. There is nothing else in this one but the
	/// primitives that they belong to.
	Held(Arc<Asset>),
}

impl Deref for Whole<'_> {
	type Target = Asset;

	fn deref(&self) -> &Asset {
		match self {
			Self::Kept(asset) => asset,
			Self::Held(asset) => asset,
		}
	}
}

impl Asset {
	/// A model whose meshes leave memory once a renderer has sent them to the GPU,
	/// which for most models is nearly all that they take up. Its morph targets stay,
	/// since frames add them up, and so do its clips.
	///
	/// `load` loads the model. It is called now, and again when the meshes are needed
	/// once more: by a second device, by a ray that comes near the model, by whatever
	/// else looks at its triangles, such as [`Self::pieces`]. Then they stay until they
	/// next go to a GPU. That takes as long as loading the model does, and whoever asks
	/// waits for it. So this is for what is only looked at, such as scenery that nobody
	/// picks, or for a game that tests its own shapes.
	///
	/// It has to give the same model each time, so keep the file as it is for as long
	/// as the model lives. If it can't, or gives another one, the log says so, and the
	/// model is then drawn and hit as if it had no triangles. Do all there is to do to
	/// the model in `load`:
	///
	/// ```no_run
	/// # fn open() -> Result<(), leptoskit_3d::gltf::LoadError> {
	/// use leptoskit_3d::Asset;
	/// use leptoskit_3d::gltf::LoadError;
	///
	/// let person = Asset::reloadable(|| {
	/// 	let file = std::fs::read("person.glb");
	/// 	let file = file.map_err(|why| LoadError::Resource(why.to_string()))?;
	/// 	Asset::from_slice(&file)?.with_surface_normals(["Skirt"])
	/// })?;
	/// # Ok(())
	/// # }
	/// ```
	///
	/// Its embedded images also leave memory once on the GPU and reload alongside
	/// its meshes if another device asks. External images stay as they would without
	/// this; use [`Self::from_slice_with_reloadable_images`] or
	/// [`Self::from_file_with_reloadable_images`] in `load` to have them leave too.
	///
	/// # Errors
	///
	/// Whatever `load` returns the first time.
	pub fn reloadable(
		load: impl Fn() -> Result<Self, LoadError> + Send + Sync + 'static,
	) -> Result<Self, LoadError> {
		let mut asset = load()?;

		if asset.elsewhere.is_some() {
			return Ok(asset);
		}

		let arrays = asset.take_arrays();
		let elsewhere = Arc::new(Elsewhere {
			load: Box::new(load),
			hash: arrays.hash(),
			sizes: arrays.sizes(),
			held: Mutex::new(Some(Held {
				arrays: Arc::new(arrays),
				images: Vec::new(),
			})),
		});
		let weak = Arc::downgrade(&elsewhere);

		for (index, image) in asset.all_images_mut().enumerate() {
			let key = image.key;
			let label = if image.name.is_empty() {
				format!("embedded image #{index}")
			} else {
				image.name.clone()
			};
			let weak = Weak::clone(&weak);
			let loader: ImageLoader = Arc::new(move || {
				let elsewhere = weak
					.upgrade()
					.ok_or_else(|| "the model was dropped".to_owned())?;
				elsewhere.image(index, key)
			});
			image.make_reloadable(label, loader);
		}

		asset.elsewhere = Some(elsewhere);
		Ok(asset)
	}

	/// This model with the arrays of its meshes, which are loaded again if they are
	/// not in memory. Nothing else may read those.
	pub(crate) fn whole(&self) -> Whole<'_> {
		match &self.elsewhere {
			None => Whole::Kept(self),
			Some(elsewhere) => Whole::Held(elsewhere.get(self)),
		}
	}

	/// Lets go of the arrays of its meshes, if they can be loaded again.
	pub(crate) fn release(&self) {
		if let Some(elsewhere) = &self.elsewhere {
			elsewhere.held().take();
		}
	}

	/// Makes this a model that keeps its arrays, so that they can be changed.
	pub(crate) fn keep(&mut self) {
		let Some(elsewhere) = self.elsewhere.take() else {
			return;
		};
		let arrays = elsewhere.get(self);

		for image in self.all_images_mut() {
			if image.resident().is_none() {
				let _ = image.load();
			}

			image.keep();
		}

		self.put_arrays(Arc::unwrap_or_clone(arrays));
	}

	/// How many of each thing it has, whether or not they are in memory.
	pub(crate) fn sizes(&self) -> Sizes {
		self.elsewhere
			.as_ref()
			.map_or_else(|| self.own_sizes(), |elsewhere| elsewhere.sizes)
	}

	fn own_sizes(&self) -> Sizes {
		Sizes {
			vertices: self.vertices.len(),
			skin_vertices: self.skin_vertices.len(),
			skin_vertices_8: self.skin_vertices_8.len(),
			ink_vertices: self.ink_vertices.len(),
			knockout_vertices: self.knockout_vertices.len(),
			indices: self.indices.len(),
		}
	}

	/// Takes its arrays out, into a model with nothing else.
	fn take_arrays(&mut self) -> Self {
		let meshes = self.meshes.iter_mut().map(|mesh| Mesh {
			primitives: mesh.primitives.iter_mut().map(take_tree).collect(),
			..Mesh::default()
		});

		Self {
			meshes: meshes.collect(),
			vertices: std::mem::take(&mut self.vertices),
			skin_vertices: std::mem::take(&mut self.skin_vertices),
			skin_vertices_8: std::mem::take(&mut self.skin_vertices_8),
			ink_vertices: std::mem::take(&mut self.ink_vertices),
			knockout_vertices: std::mem::take(&mut self.knockout_vertices),
			indices: std::mem::take(&mut self.indices),
			..Self::default()
		}
	}

	fn put_arrays(&mut self, arrays: Self) {
		for (mesh, from) in self.meshes.iter_mut().zip(arrays.meshes) {
			for (primitive, from) in mesh.primitives.iter_mut().zip(from.primitives) {
				primitive.bvh = from.bvh;
			}
		}

		self.vertices = arrays.vertices;
		self.skin_vertices = arrays.skin_vertices;
		self.skin_vertices_8 = arrays.skin_vertices_8;
		self.ink_vertices = arrays.ink_vertices;
		self.knockout_vertices = arrays.knockout_vertices;
		self.indices = arrays.indices;
	}

	/// Tells its arrays from others.
	fn hash(&self) -> u128 {
		let mut hasher = Xxh3::new();

		for array in [
			bytemuck::cast_slice::<_, u8>(&self.vertices),
			bytemuck::cast_slice(&self.skin_vertices),
			bytemuck::cast_slice(&self.skin_vertices_8),
			bytemuck::cast_slice(&self.ink_vertices),
			bytemuck::cast_slice(&self.knockout_vertices),
			bytemuck::cast_slice(&self.indices),
		] {
			hasher.update(&(array.len() as u64).to_le_bytes());
			hasher.update(array);
		}

		hasher.digest128()
	}
}

/// Collects resident images in [`Asset::all_images`] order for reload lookup.
fn collect_images(asset: &Asset) -> Vec<(ImageKey, Arc<Image>)> {
	asset
		.all_images()
		.map(|image| {
			let data = image
				.resident()
				.or_else(|| image.load().ok())
				.unwrap_or_else(|| Arc::new(Image::from_pixels(1, 1, vec![255; 4])));
			(image.key, data)
		})
		.collect()
}

/// The primitive with its tree of boxes, which it then has no more.
fn take_tree(primitive: &mut Primitive) -> Primitive {
	let tree = std::mem::take(&mut primitive.bvh);
	let slopes = primitive.slopes.take();
	let taken = Primitive {
		bvh: tree,
		..primitive.clone()
	};
	primitive.slopes = slopes;
	taken
}

impl Elsewhere {
	fn held(&self) -> MutexGuard<'_, Option<Held>> {
		self.held.lock().unwrap_or_else(PoisonError::into_inner)
	}

	/// The arrays of `asset`. Others that ask while they load wait for the same ones.
	fn get(&self, asset: &Asset) -> Arc<Asset> {
		let mut held = self.held();

		if let Some(existing) = held.as_ref() {
			return Arc::clone(&existing.arrays);
		}

		let loaded = match self.load_again() {
			Ok(loaded) => loaded,
			Err(why) => {
				let name = asset.node_names().next().unwrap_or_default();
				log::warn!(
					target: leptoskit_log::target::GPU,
					"the meshes of the model {name:?} are missing: {why}"
				);
				Held {
					arrays: Arc::new(self.blank(asset)),
					images: Vec::new(),
				}
			}
		};
		let arrays = Arc::clone(&loaded.arrays);
		*held = Some(loaded);
		arrays
	}

	/// Returns the reloaded embedded image at `index`, reusing the current reload pass
	/// when one is already held in memory.
	fn image(&self, index: usize, expected: ImageKey) -> Result<Arc<Image>, String> {
		let held = self.held();

		if let Some((key, image)) = held.as_ref().and_then(|entry| entry.images.get(index)) {
			if *key == expected {
				return Ok(Arc::clone(image));
			}

			return Err("the picture has changed".to_owned());
		}

		drop(held);
		let reloaded = self.load_again()?;
		let (key, image) = reloaded
			.images
			.get(index)
			.ok_or_else(|| "the picture is missing".to_owned())?;

		if *key != expected {
			return Err("the picture has changed".to_owned());
		}

		Ok(Arc::clone(image))
	}

	fn load_again(&self) -> Result<Held, String> {
		let mut asset = (self.load)().map_err(|why| why.to_string())?;
		asset.keep();
		let images = collect_images(&asset);
		let arrays = asset.take_arrays();

		if arrays.hash() == self.hash {
			Ok(Held {
				arrays: Arc::new(arrays),
				images,
			})
		} else {
			Err("it has changed since it was first loaded".to_owned())
		}
	}

	/// As many of each thing, all of them in one place, so that nothing shows or is
	/// hit.
	fn blank(&self, asset: &Asset) -> Asset {
		let meshes = asset.meshes.iter().map(|mesh| Mesh {
			primitives: mesh
				.primitives
				.iter()
				.map(|primitive| Primitive {
					slopes: None,
					..primitive.clone()
				})
				.collect(),
			..Mesh::default()
		});
		let sizes = self.sizes;

		Asset {
			meshes: meshes.collect(),
			vertices: vec![Vertex::default(); sizes.vertices],
			skin_vertices: vec![SkinVertex::default(); sizes.skin_vertices],
			skin_vertices_8: vec![SkinVertex8::default(); sizes.skin_vertices_8],
			ink_vertices: vec![InkVertex::default(); sizes.ink_vertices],
			knockout_vertices: vec![InkVertex::default(); sizes.knockout_vertices],
			indices: vec![0; sizes.indices],
			..Asset::default()
		}
	}
}

impl std::fmt::Debug for Elsewhere {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		f.debug_struct("Elsewhere")
			.field("hash", &self.hash)
			.field("sizes", &self.sizes)
			.field("is_held", &self.held().is_some())
			.finish_non_exhaustive()
	}
}

impl PartialEq for Elsewhere {
	fn eq(&self, other: &Self) -> bool {
		self.hash == other.hash
	}
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests {
	use std::sync::atomic::AtomicUsize;
	use std::sync::atomic::Ordering;

	use super::*;
	use crate::AssetId;
	use crate::Gpu;
	use crate::NodeId;
	use crate::Op;
	use crate::Renderer;
	use crate::Transform;
	use crate::protocol::Hit;
	use crate::renderer::fixture;
	use crate::world::World;

	/// A model whose `parts` have the normals of their surface, and how often it has
	/// been loaded.
	fn counted(
		file: fn(usize) -> Vec<u8>,
		parts: &'static [&str],
	) -> (Arc<Asset>, Arc<AtomicUsize>) {
		let times = Arc::new(AtomicUsize::new(0));
		let loads = times.clone();
		let asset = Asset::reloadable(move || {
			let asset = Asset::from_slice(&file(loads.fetch_add(1, Ordering::Relaxed)))?;
			asset.with_surface_normals(parts.iter().copied())
		});
		(Arc::new(asset.unwrap()), times)
	}

	fn person(_: usize) -> Vec<u8> {
		fixture::character(6)
	}

	fn is_held(asset: &Asset) -> bool {
		asset.elsewhere.as_ref().unwrap().held().is_some()
	}

	fn stand(world: &mut World, asset: Arc<Asset>) {
		let (node, id) = (NodeId(1), AssetId(1));
		world.apply([
			Op::LoadAsset {
				asset: id,
				path: "model.glb".into(),
			},
			Op::Spawn {
				node,
				asset: Some(id),
				parent: None,
			},
			Op::SetTransform {
				node,
				transform: Transform::from_translation(0.0, 0.0, -4.0),
			},
		]);
		world.asset_loaded(id, Ok(asset));
		world.advance(0.1);
	}

	/// What rays from the camera's place meet, those in a grid over `width` metres.
	fn hits(world: &World, width: f32) -> Vec<Hit> {
		let steps = (-8..=8).flat_map(|x| (-8..=8).map(move |y| [x, y]));
		let rays = steps.map(|step| step.map(|step| step as f32 / 8.0 * width));
		let rays = rays.map(|[x, y]| [x, y + 1.0, 4.0]);
		rays.flat_map(|from| world.raycast(from, [0.0, 0.0, -1.0], 100.0))
			.collect()
	}

	#[test]
	fn the_meshes_come_back_when_something_asks_for_them() {
		let (asset, times) = counted(person, &["skin"]);
		let kept = Asset::from_slice(&person(0)).unwrap();
		let kept = Arc::new(kept.with_surface_normals(["skin"]).unwrap());
		assert!(asset.vertices.is_empty() && asset.indices.is_empty());
		assert_eq!(asset.vertex_count(), kept.vertex_count());
		assert_eq!(asset.triangle_count(), kept.triangle_count());
		assert_eq!(asset.hash(), Asset::default().hash());
		assert_eq!(asset.whole().hash(), kept.hash());

		let (mut world, mut other) = (World::new(), World::new());
		stand(&mut world, asset.clone());
		stand(&mut other, kept);
		asset.release();
		assert!(!is_held(&asset));
		assert_eq!(world.raycast([50.0, 0.0, 4.0], [0.0, 0.0, -1.0], 9.0), []);
		assert_eq!(times.load(Ordering::Relaxed), 1, "no ray came near");

		let expected = hits(&other, 2.0);
		assert!(!expected.is_empty());
		assert_eq!(hits(&world, 2.0), expected);
		assert!(is_held(&asset));
		assert_eq!(times.load(Ordering::Relaxed), 2, "once for all rays");

		asset.release();
		let mut asset = (*asset).clone();
		asset.keep();
		assert!(asset.elsewhere.is_none());
		assert_eq!(asset.hash(), asset.whole().hash());
		assert!(!asset.meshes[0].primitives[0].bvh.is_empty());
		assert_eq!(times.load(Ordering::Relaxed), 3);
	}

	#[test]
	fn a_model_is_drawn_the_same_and_then_leaves_memory() {
		let gpu = match Gpu::headless() {
			Ok(gpu) => gpu,
			Err(error) if error.is_unavailable() => {
				println!("skipping: {error}");

				return;
			}
			Err(error) => panic!("{error}"),
		};

		let (asset, times) = counted(person, &["skin"]);
		let kept = Asset::from_slice(&person(0)).unwrap();
		let kept = Arc::new(kept.with_surface_normals(["skin"]).unwrap());
		let draw = |gpu: &Gpu, asset: &Arc<Asset>| {
			let mut renderer = Renderer::new(gpu);
			stand(renderer.world_mut(), asset.clone());
			renderer.render_to_rgba(48, 48).unwrap()
		};

		let expected = draw(&gpu, &kept);
		assert!(expected.iter().any(|value| *value != expected[0]));
		let is_the_same = |gpu| draw(gpu, &asset) == expected;
		assert!(is_the_same(&gpu));
		assert!(!is_held(&asset), "the GPU has it");
		assert!(is_the_same(&gpu));
		assert_eq!(
			times.load(Ordering::Relaxed),
			1,
			"it is on this one already"
		);

		let other = Gpu::headless().unwrap();
		assert!(is_the_same(&other));
		assert_eq!(
			times.load(Ordering::Relaxed),
			2,
			"another asks for it again"
		);
		assert!(!is_held(&asset));
	}

	#[test]
	fn another_model_in_its_place_is_not_drawn_or_hit() {
		fn changed(times: usize) -> Vec<u8> {
			if times == 0 {
				fixture::character(6)
			} else {
				fixture::lit_cube()
			}
		}

		fn gone(times: usize) -> Vec<u8> {
			if times == 0 {
				fixture::character(6)
			} else {
				Vec::new()
			}
		}

		for file in [changed as fn(usize) -> Vec<u8>, gone] {
			let (asset, times) = counted(file, &[]);
			let sizes = asset.whole().own_sizes();
			let mut world = World::new();
			stand(&mut world, asset.clone());
			assert!(!hits(&world, 2.0).is_empty());

			asset.release();
			assert_eq!(hits(&world, 2.0), []);
			assert_eq!(asset.whole().own_sizes(), sizes);
			assert_eq!(asset.whole().sizes(), asset.sizes());
			let zero = Vertex::default();
			assert!(asset.whole().vertices.iter().all(|vertex| *vertex == zero));
			assert_eq!(times.load(Ordering::Relaxed), 2, "it does not try for ever");
		}
	}
}
