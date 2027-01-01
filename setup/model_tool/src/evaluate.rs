//! One evaluation is one transaction. Results are built or taken from the cache into a
//! private folder, reloaded and checked there, and only then named as a revision.
//! Nothing that a reader can reach changes unless every check passed.
use crate::{
	failure::{Code, Failure, Result},
	package::{self, Buffers, Measured, Surface},
	recipe::{Encoding, Material, Op, Output, Profile, Recipe, Revolve, Source, Texture},
	revolve::Grid,
	slots::SlotPool,
	store::Store,
	texture::{self, Map},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
	collections::BTreeMap,
	fmt::Write,
	fs,
	path::{Path, PathBuf},
	thread,
};

/// Part of every key. Raise an operator's number when its output bytes change.
const SCHEMA: &str = concat!("leptoskit-model/1/", env!("CARGO_PKG_VERSION"));
const REVOLVE: u32 = 1;
const TEXTURE: u32 = 1;
const MAX_HELPER_SLOTS: usize = 7;
const NORMAL_ENCODE_WEIGHT: usize = 5;
const DEFAULT_ENCODE_WEIGHT: usize = 3;
const WEIGHT_SCALE: usize = 100;
const REVISION_CHARS: usize = 16;
const RAMP: [usize; 2] = [crate::kernel::RAMP_WIDTH; 2];
const MAX_TEXTURE: usize = 4096;
const MESH: &str = "mesh";
const IMAGE: &str = "texture";

/// The lock file: every outside file a recipe may read, with its digest.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
	version: u32,
	inputs: BTreeMap<String, Locked>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
enum Locked {
	/// Rows of red, green, blue bytes from the top left, with no header.
	Rgb8 {
		file: String,
		sha256: String,
		width: usize,
		height: usize,
	},
}

/// An input whose bytes matched the lock when the evaluation began.
struct Pixels {
	path: PathBuf,
	sha256: String,
	size: [usize; 2],
}

pub struct Project {
	pub recipe: Recipe,
	inputs: BTreeMap<String, Pixels>,
}

/// What one revision holds. Written once beside its files and never changed.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
	#[serde(rename = "revision")]
	pub id: String,
	/// The recipe with every default written out.
	pub recipe: Value,
	/// Each result and the key of what produced it. Equal keys mean equal bytes.
	pub results: BTreeMap<String, String>,
	pub outputs: Vec<Part>,
	pub textures: Vec<Picture>,
}

/// One published model file and what the game loader found in it.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Part {
	pub file: String,
	pub node: String,
	pub mesh: String,
	pub level: usize,
	pub material: String,
	pub sha256: String,
	pub bytes: usize,
	#[serde(flatten)]
	pub measured: Measured,
	pub checks: Vec<Checked>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Checked {
	pub check: String,
	pub measured: Value,
	pub allowed: Value,
	pub ok: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Picture {
	pub file: String,
	pub step: String,
	pub sha256: String,
	pub bytes: usize,
	pub width: usize,
	pub height: usize,
}

pub fn sha256(bytes: &[u8]) -> String {
	hex(&Sha256::digest(bytes))
}

fn hex(bytes: &[u8]) -> String {
	bytes.iter().fold(String::new(), |mut text, byte| {
		let _ = write!(text, "{byte:02x}");
		text
	})
}

fn key(parts: &Value) -> String {
	sha256(json!([SCHEMA, parts]).to_string().as_bytes())
}

fn read(path: &Path) -> Result<Vec<u8>> {
	fs::read(path).map_err(|error| Failure::io("read", path, &error))
}

// A recipe reads only what sits under its own folder, whatever a link points at.
fn inside(folder: &Path, relative: &str, field: &str) -> Result<PathBuf> {
	let refuse = |why: &str| {
		Failure::new(
			Code::InvalidInput,
			format!("`{relative}` {why}"),
			"use a path below the recipe's folder, without `..` or a leading `/`",
		)
		.field(field)
	};
	let path = folder.join(relative);
	let plain = Path::new(relative)
		.components()
		.all(|part| matches!(part, std::path::Component::Normal(_)));

	if !plain {
		return Err(refuse("leaves the recipe's folder"));
	}

	let real = path.canonicalize().map_err(|_| refuse("does not exist"))?;
	let root = folder
		.canonicalize()
		.map_err(|error| Failure::io("resolve", folder, &error))?;

	if !real.starts_with(root) {
		return Err(refuse("is a link that leaves the recipe's folder"));
	}

	Ok(real)
}

impl Locked {
	fn resolve(&self, folder: &Path, name: &str) -> Result<Pixels> {
		let Self::Rgb8 {
			file,
			sha256: locked,
			width,
			height,
		} = self;
		let field = format!("inputs.{name}");
		let path = inside(folder, file, &field)?;
		let bytes = read(&path)?;
		let found = sha256(&bytes);

		if &found != locked {
			return Err(Failure::new(
				Code::InvalidInput,
				format!("input `{name}` no longer matches its lock"),
				format!(
					"restore {}, or set `{field}.sha256` to the measured digest if the new file \
					 is intended",
					path.display()
				),
			)
			.field(format!("{field}.sha256"))
			.measured(found)
			.allowed(locked.as_str()));
		}

		let sized = |side: usize| side.is_power_of_two() && side <= MAX_TEXTURE;

		if !(sized(*width) && sized(*height) && width >= height)
			|| bytes.len() != width * height * 3
		{
			return Err(Failure::new(
				Code::InvalidInput,
				format!(
					"input `{name}` is {} bytes, declared {width} by {height}",
					bytes.len()
				),
				format!(
					"give a power of two up to {MAX_TEXTURE} a side, at least as wide as tall, \
					 with three bytes a pixel"
				),
			)
			.field(field)
			.measured(bytes.len())
			.allowed(width * height * 3));
		}

		Ok(Pixels {
			path,
			sha256: found,
			size: [*width, *height],
		})
	}
}

impl Project {
	/// Reads the recipe and proves every locked input before anything is built.
	pub fn load(path: &Path) -> Result<Self> {
		let text = String::from_utf8(read(path)?).map_err(|_| {
			Failure::new(
				Code::InvalidRecipe,
				"the recipe is not UTF-8 text",
				"save it as UTF-8",
			)
		})?;
		let recipe = Recipe::parse(&text)?;
		let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
		let folder = folder.unwrap_or(Path::new("."));
		let mut inputs = BTreeMap::new();

		if let Some(lock) = &recipe.inputs {
			let lock_path = inside(folder, lock, "inputs")?;
			let refuse = |why: String| {
				Failure::new(
					Code::InvalidInput,
					format!("the lock file {lock} {why}"),
					"write it as {\"version\": 1, \"inputs\": {NAME: {\"kind\": \"rgb8\", \"file\": \
					 PATH, \"sha256\": HEX, \"width\": N, \"height\": N}}}",
				)
				.field("inputs")
			};
			let parsed: Lock = serde_json::from_slice(&read(&lock_path)?)
				.map_err(|error| refuse(format!("is not valid: {error}")))?;

			if parsed.version != crate::recipe::VERSION {
				return Err(refuse(format!("has version {}, not 1", parsed.version)));
			}

			let folder = lock_path.parent().unwrap_or(folder);

			for (name, locked) in &parsed.inputs {
				inputs.insert(name.clone(), locked.resolve(folder, name)?);
			}
		}

		let project = Self { recipe, inputs };
		project.sources()?;
		Ok(project)
	}

	fn sources(&self) -> Result<()> {
		for (index, step) in self.recipe.steps.iter().enumerate() {
			let Op::Texture(texture) = &step.op else {
				continue;
			};
			let Source::Input { name } = &texture.source else {
				continue;
			};

			if !self.inputs.contains_key(name) {
				let known: Vec<_> = self.inputs.keys().collect();
				return Err(Failure::new(
					Code::UnknownReference,
					format!(
						"step `{}` reads input `{name}`, which the lock does not list",
						step.id
					),
					"name a locked input, or add this one to the lock file with its digest",
				)
				.step(&step.id)
				.field(format!("steps[{index}].source.name"))
				.allowed(json!(known)));
			}
		}

		Ok(())
	}

	fn texture_size(&self, texture: &Texture) -> [usize; 2] {
		match &texture.source {
			Source::Input { name } => self.inputs[name].size,
			Source::VisibilityRamp {} => RAMP,
		}
	}

	fn texture_key(&self, texture: &Texture) -> String {
		let source = match &texture.source {
			Source::Input { name } => {
				let pixels = &self.inputs[name];
				json!({"sha256": pixels.sha256, "size": pixels.size})
			}
			Source::VisibilityRamp {} => json!({"ramp": RAMP}),
		};
		key(&json!([
			"texture",
			TEXTURE,
			texture::encoder_identity(),
			texture.encoding,
			source
		]))
	}

	fn material_key(&self, material: &Material) -> String {
		let textures: Vec<_> = material
			.textures()
			.map(|id| self.texture_key(self.texture(id)))
			.collect();
		key(&json!(["material", material, textures]))
	}

	// Validation proved these references, so a miss here is a bug in this file.
	fn texture(&self, id: &str) -> &Texture {
		match self.recipe.step(id) {
			Some((_, step)) => match &step.op {
				Op::Texture(texture) => texture,
				_ => unreachable!("validated as a texture"),
			},
			None => unreachable!("validated as a step"),
		}
	}

	fn parts(&self, output: &Output) -> (&Revolve, &Material) {
		let find = |id: &str| self.recipe.step(id).map(|(_, step)| &step.op);

		match (find(&output.mesh), find(&output.material)) {
			(Some(Op::Revolve(shape)), Some(Op::Material(material))) => (shape, material),
			_ => unreachable!("validated as a surface and a material"),
		}
	}

	/// The key of every result, by name. A changed key is a changed result.
	pub fn results(&self) -> BTreeMap<String, String> {
		let mut results = BTreeMap::new();

		for step in &self.recipe.steps {
			match &step.op {
				Op::Revolve(shape) => {
					for level in 0..shape.levels() {
						results.insert(format!("{}[{level}]", step.id), mesh_key(shape, level));
					}
				}
				Op::Texture(texture) => {
					results.insert(step.id.clone(), self.texture_key(texture));
				}
				Op::Material(material) => {
					results.insert(step.id.clone(), self.material_key(material));
				}
			}
		}

		results
	}

	/// The results an evaluation builds or takes from the cache, in the order it does.
	fn built(&self) -> Vec<String> {
		let steps = self.recipe.steps.iter();
		let mut names: Vec<_> = steps
			.filter(|step| matches!(step.op, Op::Texture(_)))
			.map(|step| step.id.clone())
			.collect();

		for output in &self.recipe.outputs {
			let name = format!("{}[{}]", output.mesh, output.level);

			if !names.contains(&name) {
				names.push(name);
			}
		}

		names
	}

	/// Names the revision by everything that decides its bytes.
	pub fn revision(&self) -> String {
		let inputs: BTreeMap<_, _> = self
			.inputs
			.iter()
			.map(|(name, pixels)| (name, &pixels.sha256))
			.collect();
		let mut id = key(&json!([
			"revision",
			self.recipe.to_value(),
			inputs,
			self.results()
		]));
		id.truncate(REVISION_CHARS);
		id
	}

	/// What an evaluation would build, without building it.
	pub fn estimate(&self) -> Value {
		let mut meshes = Vec::new();
		let mut textures = Vec::new();

		for step in &self.recipe.steps {
			match &step.op {
				Op::Revolve(shape) => {
					for level in 0..shape.levels() {
						let triangles = Grid::of(shape, level).triangles();
						meshes
							.push(json!({"step": step.id, "level": level, "triangles": triangles}));
					}
				}
				Op::Texture(texture) => {
					let [width, height] = self.texture_size(texture);
					textures.push(json!({
						"step": step.id, "file": texture.file, "width": width, "height": height
					}));
				}
				Op::Material(_) => {}
			}
		}

		json!({
			"revision": self.revision(),
			"steps": self.recipe.steps.len(),
			"meshes": meshes,
			"textures": textures,
			"outputs": self.recipe.outputs.iter().map(|o| &o.file).collect::<Vec<_>>(),
		})
	}
}

// Each level is keyed alone, so adding or editing one level leaves the others cached.
fn mesh_key(shape: &Revolve, level: usize) -> String {
	let mut value = json!(shape);
	let levels = &mut value["profile"]["levels"];
	*levels = json!([levels[level]]);
	key(&json!(["revolve", REVOLVE, value]))
}

/// Which results an evaluation built and which it took from the cache.
#[derive(Default)]
struct Work {
	rebuilt: Vec<String>,
	reused: Vec<String>,
	/// Encoder processes started. None when every texture was cached.
	children: usize,
}

impl Work {
	fn note(&mut self, name: String, cached: bool) {
		if cached {
			self.reused.push(name);
		} else {
			self.rebuilt.push(name);
		}
	}
}

fn encoder(encoding: Encoding) -> Map {
	match encoding {
		Encoding::Colour => Map::Colour,
		Encoding::Normal => Map::Normal,
		Encoding::Data => Map::Visibility,
	}
}

fn texture_weight(texture: &Texture) -> usize {
	if matches!(texture.source, Source::VisibilityRamp {}) {
		return 1;
	}

	match texture.encoding {
		Encoding::Normal => NORMAL_ENCODE_WEIGHT,
		Encoding::Colour | Encoding::Data => DEFAULT_ENCODE_WEIGHT,
	}
}

fn distribute_threads(chunk: &[(&str, &Texture)], budget: usize) -> Vec<usize> {
	let mut shares = vec![1_usize; chunk.len()];
	let mut spare = budget.saturating_sub(chunk.len());

	if spare == 0 {
		return shares;
	}

	let weights: Vec<usize> = chunk
		.iter()
		.map(|&(_, tex)| {
			if matches!(tex.source, Source::VisibilityRamp {}) {
				0
			} else {
				texture_weight(tex)
			}
		})
		.collect();
	let total_weight: usize = weights.iter().sum();

	if total_weight == 0 {
		return shares;
	}

	for (share, &weight) in shares.iter_mut().zip(&weights) {
		*share += (spare * weight) / total_weight;
	}

	let used: usize = shares.iter().sum();
	spare = budget.saturating_sub(used);

	while spare > 0 {
		let best = weights
			.iter()
			.enumerate()
			.filter(|&(_, &weight)| weight > 0)
			.max_by_key(|&(idx, &weight)| (weight * WEIGHT_SCALE) / shares[idx]);

		let Some((idx, _)) = best else {
			break;
		};

		shares[idx] += 1;
		spare -= 1;
	}

	shares
}

impl Project {
	fn pixels(&self, texture: &Texture) -> Result<Vec<[u8; 3]>> {
		match &texture.source {
			Source::Input { name } => {
				let bytes = read(&self.inputs[name].path)?;
				Ok(bytes.as_chunks().0.to_vec())
			}
			Source::VisibilityRamp {} => {
				let [width, height] = RAMP;
				Ok((0..width * height)
					.map(|i| [(i % width) as u8; 3])
					.collect())
			}
		}
	}

	fn encode_texture(
		&self,
		id: &str,
		texture: &Texture,
		scratch_parent: &Path,
		threads: usize,
	) -> Result<(Vec<u8>, usize)> {
		let refuse = |error: String| {
			Failure::new(
				Code::CodecFailed,
				format!("step `{id}` could not encode `{}`: {error}", texture.file),
				"put `ktx` from KTX-Software 4.4.2 on PATH and read its message above",
			)
			.step(id)
		};
		let size = self.texture_size(texture);

		if matches!(texture.source, Source::VisibilityRamp {}) && texture.encoding == Encoding::Data
		{
			return texture::encode_visibility_ramp_bytes(
				&texture.file,
				size,
				scratch_parent,
				threads,
			)
			.map_err(|error| refuse(format!("{error:#}")));
		}

		let pixels = self.pixels(texture)?;

		encoder(texture.encoding)
			.encode_bytes(&texture.file, size, &pixels, scratch_parent, threads)
			.map_err(|error| refuse(format!("{error:#}")))
	}

	// Encodes uncached textures with bounded parallelism, keeping step order intact.
	fn encode_pending(
		&self,
		pending: &[(&str, &Texture)],
		stage: &Path,
	) -> Result<Vec<(Vec<u8>, usize)>> {
		if pending.is_empty() {
			return Ok(Vec::new());
		}

		let pool = SlotPool::acquire_primary();
		let helpers = pool.acquire_helpers(MAX_HELPER_SLOTS);
		let budget = helpers.total_threads();

		if pending.len() == 1 || budget <= 1 {
			return pending
				.iter()
				.map(|&(id, tex)| self.encode_texture(id, tex, stage, budget))
				.collect();
		}

		texture::ensure_encoder_initialized().map_err(|error| {
			Failure::new(
				Code::CodecFailed,
				format!("could not initialise texture encoder: {error:#}"),
				"put `ktx` from KTX-Software 4.4.2 on PATH and read its message above",
			)
		})?;

		let mut results = Vec::with_capacity(pending.len());

		for chunk in pending.chunks(budget) {
			let shares = distribute_threads(chunk, budget);
			let chunk_results: Vec<Result<(Vec<u8>, usize)>> = thread::scope(|scope| {
				let handles: Vec<_> = chunk
					.iter()
					.zip(shares)
					.map(|(&(id, tex), threads)| {
						scope.spawn(move || self.encode_texture(id, tex, stage, threads))
					})
					.collect();

				handles
					.into_iter()
					.map(|handle| {
						handle.join().unwrap_or_else(|_| {
							Err(Failure::new(
								Code::CodecFailed,
								"texture encoder thread panicked",
								"retry the evaluation or report the recipe",
							))
						})
					})
					.collect()
			});

			for item in chunk_results {
				results.push(item?);
			}
		}

		Ok(results)
	}

	fn stage_file(stage: &Path, file: &str, bytes: &[u8]) -> Result<()> {
		let path = stage.join(file);
		fs::write(&path, bytes).map_err(|error| Failure::io("write", &path, &error))
	}

	/// Collects cached textures, encodes misses with bounded parallelism, and stages all files.
	fn build_textures(&self, store: &Store, stage: &Path, work: &mut Work) -> Result<Vec<Picture>> {
		let mut slots: Vec<(&str, &Texture, String, Option<Vec<u8>>)> = Vec::new();
		let mut pending: Vec<(&str, &Texture)> = Vec::new();

		for step in &self.recipe.steps {
			let Op::Texture(texture) = &step.op else {
				continue;
			};

			let key = self.texture_key(texture);
			let cached = store.cached(IMAGE, &key)?;
			work.note(step.id.clone(), cached.is_some());

			if cached.is_none() {
				pending.push((&step.id, texture));
			}

			slots.push((&step.id, texture, key, cached));
		}

		let mut encoded = self.encode_pending(&pending, stage)?.into_iter();
		let mut pictures = Vec::with_capacity(slots.len());

		for (id, texture, key, cached) in slots {
			let bytes = if let Some(bytes) = cached {
				bytes
			} else {
				let (bytes, spawned) = encoded.next().expect("one encoded result per miss");
				work.children += spawned;
				store.cache(IMAGE, &key, &bytes)?;
				bytes
			};

			Self::stage_file(stage, &texture.file, &bytes)?;
			let [width, height] = self.texture_size(texture);
			pictures.push(Picture {
				file: texture.file.clone(),
				step: id.to_owned(),
				sha256: sha256(&bytes),
				bytes: bytes.len(),
				width,
				height,
			});
		}

		Ok(pictures)
	}

	/// Stages every output model, reusing cached level buffers when inputs did not change.
	fn build_outputs(&self, store: &Store, stage: &Path, work: &mut Work) -> Result<()> {
		for output in &self.recipe.outputs {
			let (shape, _) = self.parts(output);
			let key = mesh_key(shape, output.level);
			let name = format!("{}[{}]", output.mesh, output.level);
			let cached = store.cached(MESH, &key)?;

			if !work.rebuilt.contains(&name) && !work.reused.contains(&name) {
				work.note(name, cached.is_some());
			}

			let buffers = if let Some(bytes) = cached {
				Buffers::from_bytes(&bytes).ok_or_else(|| store.damaged(MESH, &key))?
			} else {
				let buffers = self.buffers(output)?;
				store.cache(MESH, &key, &buffers.to_bytes())?;
				buffers
			};

			Self::stage_file(stage, &output.file, &self.model(output, &buffers))?;
		}

		Ok(())
	}

	/// Builds into `stage` only: step results enter the cache after step validation,
	/// while whole-file checks guard revision publication later.
	fn build(&self, store: &Store, stage: &Path, work: &mut Work) -> Result<Vec<Picture>> {
		let pictures = self.build_textures(store, stage, work)?;
		self.build_outputs(store, stage, work)?;

		Ok(pictures)
	}

	/// One level of one surface, built from nothing but the recipe.
	pub fn buffers(&self, output: &Output) -> Result<Buffers> {
		let (shape, _) = self.parts(output);
		let mesh = shape.build(output.level).map_err(|error| {
			Failure::new(
				Code::InvalidGeometry,
				format!(
					"level {} of step `{}` has no valid surface: {error:#}",
					output.level, output.mesh
				),
				"keep neighbouring rows and columns apart, so that no face loses its area",
			)
			.step(&output.mesh)
		})?;
		Ok(Buffers::of(&mesh))
	}

	/// The file an output publishes for those buffers.
	pub fn model(&self, output: &Output, buffers: &Buffers) -> Vec<u8> {
		let (_, material) = self.parts(output);
		buffers.glb(&output.node, &self.surface(material))
	}

	fn surface<'a>(&'a self, material: &'a Material) -> Surface<'a> {
		let file = |id: &'a Option<String>| id.as_deref().map(|id| self.texture(id).file.as_str());
		Surface {
			name: &material.name,
			roughness: material.roughness,
			colour_factor: material.colour_factor,
			colour: file(&material.colour),
			normal: file(&material.normal),
			visibility: file(&material.visibility),
		}
	}

	// Reload every staged file through the game loader and hold it to its checks.
	fn inspect(&self, stage: &Path) -> Result<Vec<Part>> {
		let mut parts = Vec::with_capacity(self.recipe.outputs.len());
		let mut failures = Vec::new();
		let mut kept = Vec::with_capacity(self.recipe.outputs.len());

		for (index, output) in self.recipe.outputs.iter().enumerate() {
			let (shape, material) = self.parts(output);
			let surface = self.surface(material);
			let loaded = package::reload(stage, &output.file, &output.node, &surface)?;
			let measured = package::measure(&loaded);
			let (checks, failed) = output.check(index, shape, &measured);
			failures.extend(failed);
			parts.push(Part {
				file: output.file.clone(),
				node: output.node.clone(),
				mesh: output.mesh.clone(),
				level: output.level,
				material: output.material.clone(),
				sha256: sha256(&loaded.bytes),
				bytes: loaded.bytes.len(),
				measured,
				checks,
			});
			kept.push(loaded);
		}

		drop(kept);

		let mut failures = failures.into_iter();

		match failures.next() {
			Some(first) => Err(first.related(failures.take(2))),
			None => Ok(parts),
		}
	}
}

impl Output {
	fn check(
		&self,
		index: usize,
		shape: &Revolve,
		found: &Measured,
	) -> (Vec<Checked>, Vec<Failure>) {
		let mut checks = Vec::new();
		let mut failures = Vec::new();
		let at = format!("outputs[{index}].checks");

		if let Some(limit) = self.checks.max_triangles {
			let ok = found.triangles <= limit;
			checks.push(Checked {
				check: "maxTriangles".into(),
				measured: json!(found.triangles),
				allowed: json!([0, limit]),
				ok,
			});

			if !ok {
				let fit = limit * Grid::of(shape, self.level).segments / found.triangles;
				failures.push(
					Failure::new(
						Code::CheckFailed,
						format!(
							"`{}` holds {} triangles, above {limit}",
							self.file, found.triangles
						),
						format!(
							"set `segments` of level {} in step `{}` to {fit} or fewer",
							self.level, self.mesh
						),
					)
					.step(&self.mesh)
					.field(format!("{at}.maxTriangles"))
					.measured(found.triangles)
					.allowed(json!([0, limit])),
				);
			}
		}

		let Some(size) = self.checks.size_mm else {
			return (checks, failures);
		};
		let range = size
			.target
			.map(|mm| [mm - size.tolerance, mm + size.tolerance]);
		let miss = |axis: usize| (found.size_mm[axis] - size.target[axis]).abs();
		let worst = (0..3)
			.max_by(|&a, &b| miss(a).total_cmp(&miss(b)))
			.unwrap_or(0);
		let ok = miss(worst) <= size.tolerance;
		checks.push(Checked {
			check: "sizeMm".into(),
			measured: json!(found.size_mm),
			allowed: json!(range),
			ok,
		});

		if !ok {
			let factor = size.target[worst] / found.size_mm[worst];
			failures.push(
				Failure::new(
					Code::CheckFailed,
					format!(
						"`{}` measures {:?} mm, outside {:?} by more than {} mm",
						self.file, found.size_mm, size.target, size.tolerance
					),
					self.rescale(shape, worst, factor),
				)
				.step(&self.mesh)
				.field(format!("{at}.sizeMm"))
				.measured(json!(found.size_mm))
				.allowed(json!(range)),
			);
		}

		(checks, failures)
	}

	// The edit that brings one axis back to its target, with the number to type.
	fn rescale(&self, shape: &Revolve, axis: usize, factor: f64) -> String {
		match &shape.profile {
			Profile::Superellipse(solid) => format!(
				"set `profile.halfSizeM[{axis}]` of step `{}` to {:.4}",
				self.mesh,
				solid.half_size_m[axis] * factor
			),
			Profile::Rows(_) => format!(
				"multiply every `{}` in level {} of step `{}` by {factor:.3}",
				if axis == 1 { "heightM" } else { "radiusM" },
				self.level,
				self.mesh
			),
		}
	}
}

/// Validates a recipe and its inputs and says what evaluating it would build.
pub fn check(recipe: &Path) -> Result<Value> {
	Ok(Project::load(recipe)?.estimate())
}

/// Evaluates a recipe into a store. On failure `head` and every revision stay as
/// they were, and the failure is kept for `query FOLDER status`.
pub fn run(recipe: &Path, folder: &Path) -> Result<Value> {
	let store = Store::create(folder)?;
	let outcome = transact(recipe, &store);
	store.set_last_run(&crate::failure::envelope(&outcome))?;
	outcome
}

fn transact(recipe: &Path, store: &Store) -> Result<Value> {
	store.sweep()?;
	let project = Project::load(recipe)?;
	let revision = project.revision();
	let mut work = Work::default();

	if store.has(&revision) {
		work.reused = project.built();
	} else {
		let stage = store.stage()?;
		let textures = project.build(store, stage.path(), &mut work)?;
		let record = Revision {
			outputs: project.inspect(stage.path())?,
			id: revision.clone(),
			recipe: project.recipe.to_value(),
			results: project.results(),
			textures,
		};
		store.publish(stage, &revision, &record)?;
	}

	let before = store.head()?;
	let head = store.advance(&revision)?;
	let record: Revision = store.record(&revision)?;
	Ok(json!({
		"revision": head.revision,
		"previous": head.previous,
		"unchanged": before.as_ref() == Some(&head),
		"rebuilt": work.rebuilt,
		"reused": work.reused,
		"outputs": record.outputs.iter().map(Part::brief).collect::<Vec<_>>(),
		"folder": store.folder(&revision),
		"process": {"peakRssKiB": peak_rss_kib(), "encoderProcesses": work.children},
	}))
}

impl Part {
	pub fn brief(&self) -> Value {
		json!({
			"file": self.file,
			"node": self.node,
			"level": self.level,
			"triangles": self.measured.triangles,
			"sizeMm": self.measured.size_mm,
			"checks": self.checks,
		})
	}
}

// The kernel's own high-water mark for this process. Other systems report null.
fn peak_rss_kib() -> Option<u64> {
	let status = fs::read_to_string("/proc/self/status").ok()?;
	let line = status
		.lines()
		.find_map(|line| line.strip_prefix("VmHWM:"))?;
	line.trim().strip_suffix("kB")?.trim().parse().ok()
}
