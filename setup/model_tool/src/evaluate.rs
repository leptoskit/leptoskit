//! One evaluation is one transaction. Results are built or taken from the cache into a
//! private folder, reloaded and checked there, and only then named as a revision.
//! Nothing that a reader can reach changes unless every check passed.
use crate::{
	advice,
	codec::{self, Choice, Codec, Encoder},
	digest::sha256,
	failure::{Code, Failure, Result},
	kernel,
	package::{self, Buffers, Measured, Surface},
	pins::{self, Pin, Pins},
	recipe::{
		Bound, Encoding, MODEL_FILE, Op, Profile, Recipe, Resolved, Revolve, Shape, Source,
		TEXTURE_FILE, Texture, VERSION, names_file, thinner,
	},
	revolve::{Flaw, Grid},
	seen::Remembered,
	solving::{self, Evidence, Solves},
	store::{ENCODER, INPUTS, REVISION_CHARS, Store, Writer},
	strict::{self, Fault},
	texture::Map,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
	collections::BTreeMap,
	fs::{self, File, Metadata},
	io::Read,
	path::{Path, PathBuf},
	time::SystemTime,
};

/// Part of every key, with the pin of the operation that the key names.
const SCHEMA: &str = concat!("leptoskit-model/1/", env!("CARGO_PKG_VERSION"));
const TOOL: &str = env!("CARGO_PKG_NAME");
const RAMP: [usize; 2] = [kernel::RAMP_WIDTH; 2];
const MAX_TEXTURE: usize = 4096;
/// A recipe or lock file larger than this is not one that an agent wrote.
const MAX_TEXT_BYTES: u64 = 4 << 20;
/// The largest basis there can be is less than half of this.
const MAX_INPUT_BYTES: u64 = 64 << 20;
/// Ray tests that one evaluation may ask of the visibility pass, counted as if each ray
/// were held to every box. That is the most work there can be, whatever the shape. A level
/// at the triangle limit alone needs about half of this.
pub const MAX_RAY_TESTS: u64 = 2_000_000_000;
/// What one core of a 2.3 GHz Xeon casts at 200,000 triangles, rounded down. Smaller levels
/// go faster, so an estimate is rough and on the safe side.
const RAYS_PER_SECOND: u64 = 3_000_000;
/// Further failed checks that a failure carries along.
const RELATED: usize = 2;
/// The kinds of step result that a store caches.
pub const MESH: &str = "mesh";
pub const SOLVE: &str = "solve";
pub const IMAGE: &str = "image";

/// The lock file: every outside file a recipe may read, with its digest.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
	version: u32,
	inputs: BTreeMap<String, Locked>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Locked {
	kind: Kind,
	file: String,
	sha256: String,
	/// The size of an image, and of nothing else.
	width: Option<usize>,
	height: Option<usize>,
	/// The length of any other file.
	bytes: Option<u64>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Kind {
	/// Rows of red, green, blue bytes from the top left, with no header.
	Rgb8,
	/// A neutral surface with the ways it varies.
	Basis,
	/// What was traced in several views, as JSON.
	Traces,
}

/// An input that matched the lock when the evaluation began. Its bytes are not kept,
/// because most runs take their textures from the cache. They come from `read` alone.
pub struct Outside {
	name: String,
	pub kind: Kind,
	path: PathBuf,
	pub input: Input,
	/// What spares the next run the digest of this file.
	remembered: Option<Remembered>,
}

/// One locked input as a revision records it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Input {
	pub file: String,
	pub sha256: String,
	#[serde(flatten)]
	pub extent: Extent,
}

/// How much an input holds, which settles its length before a byte of it is read.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
pub enum Extent {
	Pixels { width: usize, height: usize },
	Bytes { bytes: u64 },
}

pub struct Project {
	pub recipe: Recipe,
	inputs: BTreeMap<String, Outside>,
	/// What the fits of the recipe rest on, read and held to each other.
	pub evidence: Evidence,
}

/// Everything that decides the bytes of an evaluation, settled before any are built.
pub struct Plan<'a> {
	project: &'a Project,
	pub parts: Vec<Resolved<'a>>,
	encoder: Option<&'a Encoder>,
	pins: Pins,
	/// The key of every result, by name. A changed key is a changed result.
	pub results: BTreeMap<String, String>,
	pub revision: String,
}

/// What one revision holds. Written once beside its files and never changed.
#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
	#[serde(rename = "revision")]
	pub id: String,
	pub tool: Tool,
	/// What encoded the textures. None when the recipe has none.
	pub codec: Option<Codec>,
	/// The recipe with every default written out.
	pub recipe: Value,
	/// Every file the recipe read, by the name the lock gives it.
	pub inputs: BTreeMap<String, Input>,
	/// Each result and the key of what produced it. Equal keys mean equal bytes.
	pub results: BTreeMap<String, String>,
	pub outputs: Vec<Part>,
	pub textures: Vec<Picture>,
	/// What each fit and warp found, by the id of its step.
	#[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
	pub solves: BTreeMap<String, Value>,
}

/// The program that evaluated, and the version of each operation in it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct Tool {
	pub name: String,
	pub version: String,
	pub operations: BTreeMap<String, u32>,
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

/// The textures of an evaluation, each with the bytes of its file.
type Textures = Vec<(Picture, Vec<u8>)>;

/// A failed check and how far it missed, as a share of what was allowed.
struct Miss {
	excess: f64,
	failure: Failure,
}

/// The visibility work of one level of one step.
struct Load<'a> {
	tests: u64,
	step: usize,
	id: &'a str,
	level: usize,
	grid: Grid,
}

pub fn key(parts: &Value) -> String {
	sha256(json!([SCHEMA, parts]).to_string().as_bytes())
}

fn read(path: &Path) -> Result<Vec<u8>> {
	fs::read(path).map_err(|error| Failure::io("read", path, &error))
}

// A path may name a pipe that never ends, or a file far larger than it is said to be.
// Its kind and its length are settled before a byte of it is read.
fn regular(path: &Path) -> Result<Metadata> {
	let data = fs::metadata(path).map_err(|error| Failure::io("read", path, &error))?;

	if data.is_file() {
		return Ok(data);
	}

	Err(Failure::new(
		Code::InvalidInput,
		format!("{} is not a regular file", path.display()),
		"name a file; folders, pipes and devices are not read",
	))
}

/// The bytes of a file that an agent wrote: a regular file within the text limit.
pub fn written(path: &Path) -> Result<Vec<u8>> {
	let length = regular(path)?.len();

	if length > MAX_TEXT_BYTES {
		return Err(Failure::new(
			Code::LimitExceeded,
			format!("{} is {length} bytes", path.display()),
			format!("keep it within {MAX_TEXT_BYTES} bytes"),
		)
		.measured(length)
		.allowed(json!([0, MAX_TEXT_BYTES])));
	}

	read(path)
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

impl Outside {
	fn field(&self) -> String {
		format!("inputs.{}", self.name)
	}

	fn declared(&self) -> u64 {
		match self.input.extent {
			Extent::Pixels { width, height } => (width * height * 3) as u64,
			Extent::Bytes { bytes } => bytes,
		}
	}

	// Fails unless a file of this length can be the image that the lock declares.
	fn sized(&self, found: u64) -> Result<()> {
		if found == self.declared() {
			return Ok(());
		}

		let (declared, next) = match self.input.extent {
			Extent::Pixels { width, height } => (
				format!("{width} by {height}"),
				"declare the size the file has, with three bytes a pixel and no header",
			),
			Extent::Bytes { bytes } => (
				format!("{bytes}"),
				"set `bytes` and `sha256` in the lock to those of the file if it is the right one",
			),
		};
		Err(Failure::new(
			Code::InvalidInput,
			format!(
				"input `{}` is {found} bytes, declared {declared}",
				self.name
			),
			next,
		)
		.field(self.field())
		.measured(found)
		.allowed(self.declared()))
	}

	fn look(&self) -> Result<Metadata> {
		let data = regular(&self.path).map_err(|failure| failure.field(self.field()))?;
		self.sized(data.len())?;
		Ok(data)
	}

	/// Proves that the file is the one that the lock lists, by its bytes, or by what an
	/// earlier run noted of them while the file stands as it stood then.
	fn prove(&mut self, noted: &[Remembered], now: SystemTime) -> Result<()> {
		let before = self.look()?;
		let wanted = &self.input.sha256;
		let known = noted
			.iter()
			.find(|known| known.identity == *wanted && known.is_of(&before));
		self.remembered = if let Some(known) = known {
			Some(known.clone())
		} else {
			self.read()?;
			Remembered::of([&before, &self.look()?], now, wanted.as_str())
		};
		Ok(())
	}

	/// The bytes of the file, if they are the ones that the lock lists. The file can
	/// change between any two looks at it, so what is proved here is the very buffer
	/// that is returned, and never what an earlier look found.
	pub fn read(&self) -> Result<Vec<u8>> {
		let Self { path, input, .. } = self;
		let (field, declared) = (self.field(), self.declared());
		self.look()?;

		// A file that has grown since is read no further than it takes to tell.
		let mut bytes = Vec::new();
		File::open(path)
			.and_then(|file| file.take(declared + 1).read_to_end(&mut bytes))
			.map_err(|error| Failure::io("read", path, &error).field(field.as_str()))?;
		self.sized(bytes.len() as u64)?;
		let found = sha256(&bytes);

		if found == input.sha256 {
			return Ok(bytes);
		}

		Err(Failure::new(
			Code::InvalidInput,
			format!("input `{}` no longer matches its lock", self.name),
			format!(
				"restore {}, or set `{field}.sha256` to the measured digest if the new file is \
				 intended",
				path.display()
			),
		)
		.field(format!("{field}.sha256"))
		.measured(found)
		.allowed(input.sha256.as_str()))
	}
}

impl Locked {
	// The size of an image or the length of anything else, settled so that no count of bytes
	// that follows from it can overflow.
	fn extent(&self, name: &str) -> Result<Extent> {
		let field = format!("inputs.{name}");
		let refuse = |what: String, next: String| {
			Failure::new(Code::InvalidInput, format!("input `{name}` {what}"), next)
				.field(field.as_str())
		};

		match (self.kind, self.width, self.height, self.bytes) {
			(Kind::Rgb8, Some(width), Some(height), None) => {
				let sized = |side: usize| side.is_power_of_two() && side <= MAX_TEXTURE;

				if sized(width) && sized(height) && width >= height {
					return Ok(Extent::Pixels { width, height });
				}

				Err(refuse(
					format!("is declared {width} by {height}"),
					format!(
						"give a power of two up to {MAX_TEXTURE} a side, at least as wide as tall"
					),
				)
				.measured(json!([width, height]))
				.allowed(json!([1, MAX_TEXTURE])))
			}
			(Kind::Rgb8, ..) => Err(refuse(
				"is an image and needs a `width` and a `height`".into(),
				"give both in pixels, and no `bytes`".into(),
			)),
			(_, None, None, Some(bytes)) if bytes <= MAX_INPUT_BYTES => Ok(Extent::Bytes { bytes }),
			(..) => Err(refuse(
				"is no image and needs its length in `bytes`".into(),
				format!("give `bytes`, at most {MAX_INPUT_BYTES}, and no `width` or `height`"),
			)),
		}
	}

	fn resolve(&self, folder: &Path, name: &str) -> Result<Outside> {
		let extent = self.extent(name)?;
		Ok(Outside {
			name: name.to_owned(),
			kind: self.kind,
			path: inside(folder, &self.file, &format!("inputs.{name}"))?,
			input: Input {
				file: self.file.clone(),
				sha256: self.sha256.clone(),
				extent,
			},
			remembered: None,
		})
	}
}

impl Project {
	/// Reads the recipe and proves every locked input before anything is built.
	pub fn load(path: &Path) -> Result<Self> {
		Self::recall(path, &[], SystemTime::now())
	}

	/// The same, sparing the digest of an input that stands as it was `noted`.
	pub fn recall(path: &Path, noted: &[Remembered], now: SystemTime) -> Result<Self> {
		let text = String::from_utf8(written(path)?).map_err(|_| {
			Failure::new(
				Code::InvalidRecipe,
				"the recipe is not UTF-8 text",
				"save it as UTF-8",
			)
		})?;
		let mut project = Self {
			recipe: Recipe::parse(&text)?,
			inputs: BTreeMap::new(),
			evidence: Evidence::default(),
		};
		project.bound()?;
		let folder = path.parent().filter(|p| !p.as_os_str().is_empty());
		let folder = folder.unwrap_or(Path::new("."));

		if let Some(lock) = &project.recipe.inputs {
			let lock_path = inside(folder, lock, "inputs")?;
			let refuse = |fault: Fault| {
				Failure::new(
					Code::InvalidInput,
					format!("the lock file {lock} is not valid: {}", fault.message),
					"write it as {\"version\": 1, \"inputs\": {NAME: {\"kind\": \"rgb8\", \"file\": \
					 PATH, \"sha256\": HEX, \"width\": N, \"height\": N}}}; a basis or traces \
					 give their length in `bytes` instead of a width and a height",
				)
				.field(if fault.path.starts_with("inputs") {
					fault.path
				} else {
					"inputs".into()
				})
			};
			let bytes = written(&lock_path)?;
			let parsed: Lock = std::str::from_utf8(&bytes)
				.map_err(|_| Fault::at("", "it is not UTF-8 text"))
				.and_then(strict::parse)
				.and_then(strict::read)
				.map_err(refuse)?;

			if parsed.version != VERSION {
				return Err(refuse(Fault::at(
					"",
					format!("it has version {}, not {VERSION}", parsed.version),
				)));
			}

			let folder = lock_path.parent().unwrap_or(folder);

			for (name, locked) in &parsed.inputs {
				let mut outside = locked.resolve(folder, name)?;

				// Anything else is proved as it is read, which is always.
				if outside.kind == Kind::Rgb8 {
					outside.prove(noted, now)?;
				}

				project.inputs.insert(name.clone(), outside);
			}
		}

		project.sources()?;
		project.evidence = Evidence::read(&project.recipe, &project.inputs)?;
		Ok(project)
	}

	/// What to note of the inputs, for the next run to recall.
	pub fn remembered(&self) -> Vec<&Remembered> {
		self.inputs
			.values()
			.filter_map(|pixels| pixels.remembered.as_ref())
			.collect()
	}

	// The pixels that a texture step names, or the refusal that lists the names there
	// are. None for a source that reads no file.
	fn input(&self, texture: &Texture) -> Result<Option<&Outside>> {
		let Source::Input { name } = &texture.source else {
			return Ok(None);
		};

		let images = || {
			self.inputs
				.iter()
				.filter(|(_, file)| file.kind == Kind::Rgb8)
		};

		if let Some((_, pixels)) = images().find(|(known, _)| *known == name) {
			return Ok(Some(pixels));
		}

		let known: Vec<_> = images().map(|(name, _)| name).collect();
		let mut failure = Failure::new(
			Code::UnknownReference,
			format!(
				"`{}` reads input `{name}`, which the lock does not list as an image",
				texture.file
			),
			"name a locked input, or add this one to the lock file with its digest",
		)
		.allowed(json!(known));
		let mut steps = self.recipe.steps.iter().enumerate();

		if let Some((index, step)) =
			steps.find(|(_, step)| matches!(&step.op, Op::Texture(found) if found == texture))
		{
			failure = failure
				.step(&step.id)
				.field(format!("steps[{index}].source.name"));
		}

		Err(failure)
	}

	fn sources(&self) -> Result<()> {
		for step in &self.recipe.steps {
			if let Op::Texture(texture) = &step.op {
				self.input(texture)?;
			}
		}

		Ok(())
	}

	fn loads(&self) -> Vec<Load<'_>> {
		let mut loads = Vec::new();

		for (step, found) in self.recipe.steps.iter().enumerate() {
			let Op::Revolve(shape) = &found.op else {
				continue;
			};

			for level in 0..shape.levels() {
				let grid = Grid::of(shape, level);
				loads.push(Load {
					tests: kernel::visibility_tests(grid.points(), grid.triangles()),
					step,
					id: &found.id,
					level,
					grid,
				});
			}
		}

		loads
	}

	// Each level is within its own limits, and still eight of the largest would hold a
	// process for minutes. The sum is bounded here, before a point is placed.
	fn bound(&self) -> Result<()> {
		let loads = self.loads();
		let total: u64 = loads.iter().map(|load| load.tests).sum();
		// The first of the heaviest: `max_by_key` alone would name the last of equals.
		let Some(heaviest) = loads.iter().rev().max_by_key(|load| load.tests) else {
			return Ok(());
		};

		if total <= MAX_RAY_TESTS {
			return Ok(());
		}

		// Counted on the lattice, not derived: the most segments with which the heaviest
		// level fits beside the others, if any count of them does.
		let others = total - heaviest.tests;
		let with = |segments: usize| {
			let grid = heaviest.grid.with_segments(segments);
			kernel::visibility_tests(grid.points(), grid.triangles())
		};
		let least = heaviest.grid.least_segments();
		let mut fewer = (least..heaviest.grid.segments).rev();
		let (level, id) = (heaviest.level, heaviest.id);
		let next = match fewer.find(|&segments| others + with(segments) <= MAX_RAY_TESTS) {
			Some(fit) => {
				format!("set `segments` of level {level} in step `{id}` to {fit} or fewer")
			}
			None => format!(
				"no `segments` value of level {level} in step `{id}` fits: with the fewest, \
				 {least}, it asks for {}, and the other levels for {others}. Publish fewer levels, \
				 or give several of them fewer segments and rows",
				with(least)
			),
		};
		Err(Failure::new(
			Code::LimitExceeded,
			format!(
				"the recipe asks for {total} visibility tests, above the {MAX_RAY_TESTS} that one \
				 evaluation may take"
			),
			next,
		)
		.step(heaviest.id)
		.field(format!(
			"steps[{}].profile.levels[{}]",
			heaviest.step, heaviest.level
		))
		.measured(total)
		.allowed(json!([0, MAX_RAY_TESTS])))
	}

	fn textured(&self) -> bool {
		let mut steps = self.recipe.steps.iter();
		steps.any(|step| matches!(step.op, Op::Texture(_)))
	}

	/// The chosen encoder, found and named. None for a recipe without textures, which
	/// needs none.
	pub fn encoder(&self, choice: Choice) -> Result<Option<Encoder>> {
		self.textured().then(|| Encoder::of(choice)).transpose()
	}

	// As `encoder`, for a run into a store. The digest of a program is most of the time of
	// a small edit, so the store notes it with what the filesystem said about the file, and
	// it is taken again only when that no longer holds.
	fn recalled(&self, choice: Choice, writer: &Writer) -> Result<Option<Encoder>> {
		if choice == Choice::Direct || !self.textured() {
			return self.encoder(choice);
		}

		let noted: Option<Remembered> = writer.noted(ENCODER)?;
		let (encoder, now) = Encoder::recall(noted.as_ref())?;

		if let Some(now) = &now
			&& noted.as_ref() != Some(now)
		{
			writer.note(ENCODER, now)?;
		}

		Ok(Some(encoder))
	}

	/// The width and height of a texture step, from its lock entry or its kind.
	pub fn texture_size(&self, texture: &Texture) -> Result<[usize; 2]> {
		Ok(match self.input(texture)?.map(|file| file.input.extent) {
			Some(Extent::Pixels { width, height }) => [width, height],
			_ => RAMP,
		})
	}

	fn texture_key(&self, pin: &Pin, texture: &Texture, codec: &Codec) -> Result<String> {
		let source = match self.input(texture)? {
			Some(pixels) => json!(pixels.input),
			None => json!({"ramp": RAMP}),
		};
		let map = map(texture.encoding);
		Ok(key(&json!([
			"texture",
			pin,
			codec,
			map.create_options(),
			map.target(),
			source
		])))
	}

	/// Names every result and the revision by everything that decides their bytes.
	pub fn plan<'a>(&'a self, encoder: Option<&'a Encoder>) -> Result<Plan<'a>> {
		self.plan_with(encoder, pins::CURRENT)
	}

	/// The same, under pins other than the ones this build was compiled with.
	pub fn plan_with<'a>(&'a self, encoder: Option<&'a Encoder>, pins: Pins) -> Result<Plan<'a>> {
		let codec = || {
			encoder
				.map(|encoder| &encoder.codec)
				.ok_or_else(codec::missing)
		};
		let mut results = BTreeMap::new();

		for (index, step) in self.recipe.steps.iter().enumerate() {
			match &step.op {
				Op::Revolve(shape) => {
					for level in 0..shape.levels() {
						let named = mesh_key(pins.revolve, shape, level);
						results.insert(format!("{}[{level}]", step.id), named);
					}
				}
				Op::Fit(_) | Op::Warp(_) => {
					if let Some(Shape::Solved(solve)) = self.recipe.shape(index)? {
						let named = Evidence::key(&self.inputs, pins, &solve);
						results.insert(step.id.clone(), named);
					}
				}
				Op::Texture(texture) => {
					let named = self.texture_key(pins.texture, texture, codec()?)?;
					results.insert(step.id.clone(), named);
				}
				Op::Material(material) => {
					let textures = self
						.recipe
						.maps(index, material)?
						.all()
						.map(|bound| self.texture_key(pins.texture, bound.texture, codec()?))
						.collect::<Result<Vec<_>>>()?;
					let named = key(&json!(["material", material, textures]));
					results.insert(step.id.clone(), named);
				}
			}
		}

		let parts = self.recipe.resolve()?;

		for part in &parts {
			if let Shape::Solved(_) = part.shape {
				let named = solving::surface_key(&results[&part.node.mesh]);
				results.insert(part.result(), named);
			}
		}

		let inputs: BTreeMap<_, _> = self
			.inputs
			.iter()
			.map(|(name, pixels)| (name, &pixels.input.sha256))
			.collect();
		let mut revision = key(&json!([
			"revision",
			pins.glb,
			self.recipe.to_value(),
			inputs,
			results
		]));
		revision.truncate(REVISION_CHARS);
		Ok(Plan {
			project: self,
			parts,
			encoder,
			pins,
			results,
			revision,
		})
	}

	/// The pixels a texture step hands to the encoder, row by row from the top left.
	/// Those of an input are proved against the lock once more as they are read.
	pub fn pixels(&self, texture: &Texture) -> Result<Vec<[u8; 3]>> {
		if let Some(pixels) = self.input(texture)? {
			return Ok(pixels.read()?.as_chunks().0.to_vec());
		}

		let [width, height] = RAMP;
		Ok((0..width * height)
			.map(|i| [(i % width) as u8; 3])
			.collect())
	}
}

// Each level is keyed alone, so adding or editing one level leaves the others cached.
fn mesh_key(pin: &Pin, shape: &Revolve, level: usize) -> String {
	let mut value = json!(shape);
	let levels = &mut value["profile"]["levels"];
	*levels = json!([levels[level]]);
	key(&json!(["revolve", pin, value]))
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

/// What a texture step is to the encoders.
pub fn map(encoding: Encoding) -> Map {
	match encoding {
		Encoding::Colour => Map::Colour,
		Encoding::Normal => Map::Normal,
		Encoding::Data => Map::Visibility,
	}
}

// Where a surface broke, down to the row when the recipe lists its rows.
fn flawed(part: &Resolved, shape: &Revolve, flaw: &Flaw) -> Failure {
	let level = part.node.level;
	let path = format!("steps[{}].profile.levels[{level}]", part.step);
	let apart = "keep neighbouring rows and columns apart, so that no face loses its area";
	let (field, what, next) = match (flaw, &shape.profile) {
		(Flaw::Flat { rows }, Profile::Rows(_)) => (
			format!("{path}.rows[{}]", rows + 1),
			format!(
				"a face between rows {rows} and {} has no area once its corners are stored \
				 in single precision",
				rows + 1
			),
			"move that row away from the row before it, or widen `arcDeg.sweep` if it is \
			 the columns that coincide",
		),
		(Flaw::Flat { rows }, Profile::Superellipse(_)) => (
			path,
			format!(
				"a face in section {rows} has no area once its corners are stored in single \
				 precision"
			),
			"use fewer segments and sections, or a larger `halfSizeM`, so that neighbouring \
			 points stay apart",
		),
		(Flaw::Shading(error), _) => (path, format!("{error:#}"), apart),
	};
	Failure::new(
		Code::InvalidGeometry,
		format!(
			"level {level} of step `{}` has no valid surface: {what}",
			part.node.mesh
		),
		next,
	)
	.step(&part.node.mesh)
	.field(field)
}

/// One level of one revolved surface, built from nothing but the recipe.
pub fn buffers(part: &Resolved, shape: &Revolve) -> Result<Buffers> {
	let mesh = shape
		.build(part.node.level)
		.map_err(|flaw| flawed(part, shape, &flaw))?;
	Ok(Buffers::of(&mesh))
}

fn surface<'a>(part: &Resolved<'a>) -> Surface<'a> {
	let file = |bound: Option<Bound<'a>>| bound.map(|bound| bound.texture.file.as_str());
	Surface {
		name: &part.material.name,
		roughness: part.material.roughness,
		colour_factor: part.material.colour_factor,
		colour: file(part.maps.colour),
		normal: file(part.maps.normal),
		visibility: file(part.maps.visibility),
	}
}

/// The file an output publishes for those buffers.
pub fn model(part: &Resolved, buffers: &Buffers) -> Vec<u8> {
	buffers.glb(&part.node.name, &surface(part))
}

impl Plan<'_> {
	/// The results an evaluation builds or takes from the cache, in the order it does.
	fn built(&self) -> Vec<String> {
		let steps = self.project.recipe.steps.iter();
		let mut names: Vec<_> = steps
			.filter(|step| matches!(step.op, Op::Texture(_)))
			.map(|step| step.id.clone())
			.collect();

		names.extend(solving::steps(&self.project.recipe).map(|(_, id)| id.to_owned()));

		for part in &self.parts {
			let name = part.result();

			if !names.contains(&name) {
				names.push(name);
			}
		}

		names
	}

	fn encode(
		&self,
		id: &str,
		texture: &Texture,
		encoder: &Encoder,
		writer: &Writer,
	) -> Result<Vec<u8>> {
		let map = map(texture.encoding);
		let size = self.project.texture_size(texture)?;
		let pixels = self.project.pixels(texture)?;
		let refuse = |error: anyhow::Error, next: String| {
			let message = format!("step `{id}` could not encode `{}`: {error:#}", texture.file);
			Failure::new(Code::CodecFailed, message, next).step(id)
		};
		let Some(program) = &encoder.program else {
			let next = "this is a mistake in the tool; `--encoder libktx` does without that part";
			return map
				.direct(&pixels, size)
				.map_err(|error| refuse(error, next.to_owned()));
		};
		let scratch = writer.stage()?;
		map.with_program(program, scratch.path(), &pixels, size)
			.map_err(|error| {
				let next = format!(
					"check that {} is the `ktx` of KTX-Software; what it said is in the message",
					program.display()
				);
				refuse(error, next)
			})
	}

	// Takes one texture into `stage`, from the cache or through it. What comes out was read
	// where it will be published, and its digest is the one that it was proved by.
	fn texture(
		&self,
		(id, texture): (&str, &Texture),
		writer: &Writer,
		stage: &Path,
		work: &mut Work,
	) -> Result<(Picture, Vec<u8>)> {
		let encoder = self.encoder.ok_or_else(codec::missing)?;
		let pin = self.pins.texture;
		let key = self.project.texture_key(pin, texture, &encoder.codec)?;
		let to = stage.join(&texture.file);
		let cached = writer.cached_file(IMAGE, &key, &to)?;
		work.note(id.to_owned(), cached.is_some());
		let (bytes, sha256) = if let Some(cached) = cached {
			cached
		} else {
			// One to build the Basis file, one to transcode, one to validate.
			work.children += if encoder.program.is_some() { 3 } else { 0 };
			let bytes = self.encode(id, texture, encoder, writer)?;
			writer.cache_file(IMAGE, &key, &bytes)?;
			writer
				.cached_file(IMAGE, &key, &to)?
				.ok_or_else(|| writer.damaged(IMAGE, &key))?
		};
		let [width, height] = self.project.texture_size(texture)?;
		let picture = Picture {
			file: texture.file.clone(),
			step: id.to_owned(),
			sha256,
			bytes: bytes.len(),
			width,
			height,
		};
		Ok((picture, bytes))
	}

	// Build into `stage` only. The cache takes a result once the step that made it
	// has validated it; whole-file checks come later and guard the revision.
	fn build(&self, writer: &Writer, stage: &Path, work: &mut Work) -> Result<(Textures, Solves)> {
		let put = |file: &str, bytes: &[u8]| {
			let path = stage.join(file);
			fs::write(&path, bytes).map_err(|error| Failure::io("write", &path, &error))
		};
		let mut pictures = Textures::new();

		for step in &self.project.recipe.steps {
			if let Op::Texture(texture) = &step.op {
				pictures.push(self.texture((&step.id, texture), writer, stage, work)?);
			}
		}

		let mut solves = Solves::default();

		for (index, id) in solving::steps(&self.project.recipe) {
			if let Some(Shape::Solved(solve)) = self.project.recipe.shape(index)? {
				let cached = solves.take(
					&self.project.evidence,
					(id, &self.results[id]),
					&solve,
					writer,
				)?;
				work.note(id.to_owned(), cached);
			}
		}

		for part in &self.parts {
			let name = part.result();
			let key = self.results[&name].clone();
			let cached = writer.cached(MESH, &key)?;

			if !work.rebuilt.contains(&name) && !work.reused.contains(&name) {
				work.note(name, cached.is_some());
			}

			let made = if let Some(bytes) = cached {
				Buffers::from_bytes(&bytes).ok_or_else(|| writer.damaged(MESH, &key))?
			} else {
				let made = match part.shape {
					Shape::Revolve(shape) => buffers(part, shape)?,
					Shape::Solved(solve) => {
						solves.surface(&self.project.evidence, &part.node.mesh, &solve)?
					}
				};
				writer.cache(MESH, &key, &made.to_bytes())?;
				made
			};
			put(&part.output.file, &model(part, &made))?;
		}

		Ok((pictures, solves))
	}

	// Reload every staged model through the game loader and hold it to its checks. Levels
	// share their textures, so those are read once, when they are staged.
	fn inspect(&self, stage: &Path, textures: &Textures) -> Result<Vec<Part>> {
		let staged = |name: &str| {
			let mut textures = textures.iter();
			let found = textures.find(|(picture, _)| picture.file == name);
			found
				.map(|(_, bytes)| bytes.clone())
				.ok_or_else(|| format!("`{name}` is not a texture of this recipe"))
		};
		let mut parts = Vec::new();
		let mut misses = Vec::new();

		for part in &self.parts {
			let (file, node) = (&part.output.file, part.node);
			let loaded = package::reload(stage, file, &node.name, &surface(part), staged)?;
			let measured = package::measure(&loaded);
			let (checks, failed) = gauge(part, &measured);
			misses.extend(failed);
			parts.push(Part {
				file: file.clone(),
				node: node.name.clone(),
				mesh: node.mesh.clone(),
				level: node.level,
				material: node.material.clone(),
				sha256: sha256(&loaded.bytes),
				bytes: loaded.bytes.len(),
				measured,
				checks,
			});
		}

		// The check that missed by the most leads, and the others follow in that order.
		misses.sort_by(|a, b| b.excess.total_cmp(&a.excess));
		let mut failures = misses.into_iter().map(|miss| miss.failure);

		match failures.next() {
			Some(first) => Err(first.related(failures.take(RELATED))),
			None => Ok(parts),
		}
	}

	fn record(
		&self,
		outputs: Vec<Part>,
		textures: Vec<Picture>,
		solves: BTreeMap<String, Value>,
	) -> Revision {
		let versions = [
			("revolve", self.pins.revolve.version),
			("fit", self.pins.fit.version),
			("warp", self.pins.warp.version),
			("texture", self.pins.texture.version),
			("glb", self.pins.glb.version),
		];
		let inputs = self.project.inputs.iter();
		Revision {
			id: self.revision.clone(),
			tool: Tool {
				name: TOOL.to_owned(),
				version: env!("CARGO_PKG_VERSION").to_owned(),
				operations: versions
					.map(|(name, version)| (name.to_owned(), version))
					.into(),
			},
			codec: self.encoder.map(|encoder| encoder.codec.clone()),
			recipe: self.project.recipe.to_value(),
			inputs: inputs
				.map(|(name, pixels)| (name.clone(), pixels.input.clone()))
				.collect(),
			results: self.results.clone(),
			outputs,
			textures,
			solves,
		}
	}

	/// What an evaluation would build, without building it.
	pub fn estimate(&self) -> Result<Value> {
		let loads = self.project.loads();
		let tests: u64 = loads.iter().map(|load| load.tests).sum();
		let points = loads.iter().map(|load| load.grid.points());
		let solved = self.project.evidence.effort(&self.parts);
		let rays = kernel::rays(points.sum::<usize>() + solved.points);
		let mut meshes: Vec<_> = loads
			.iter()
			.map(|load| {
				json!({
					"step": load.id, "level": load.level, "triangles": load.grid.triangles(),
					"visibilityTests": load.tests
				})
			})
			.collect();
		meshes.extend(solved.meshes);
		let mut textures = Vec::new();

		for step in &self.project.recipe.steps {
			if let Op::Texture(texture) = &step.op {
				let [width, height] = self.project.texture_size(texture)?;
				textures.push(json!({
					"step": step.id, "file": texture.file, "width": width, "height": height
				}));
			}
		}

		let recipe = &self.project.recipe;
		Ok(json!({
			"revision": self.revision,
			"steps": recipe.steps.len(),
			"meshes": meshes,
			"textures": textures,
			"outputs": recipe.outputs.iter().map(|o| &o.file).collect::<Vec<_>>(),
			"work": {
				"visibilityTests": tests,
				"allowed": MAX_RAY_TESTS,
				"estimatedSeconds": rays as f64 / RAYS_PER_SECOND as f64 + solved.seconds,
			},
		}))
	}
}

// Holds one reloaded file to the checks of its output.
fn gauge(part: &Resolved, found: &Measured) -> (Vec<Checked>, Vec<Miss>) {
	let mut checks = Vec::new();
	let mut misses = Vec::new();
	let (output, node) = (part.output, part.node);
	let at = format!("outputs[{}].checks", part.index);

	if let Some(limit) = output.checks.max_triangles {
		let ok = found.triangles <= limit;
		checks.push(Checked {
			check: "maxTriangles".into(),
			measured: json!(found.triangles),
			allowed: json!([0, limit]),
			ok,
		});

		if !ok {
			misses.push(Miss {
				excess: found.triangles as f64 / limit.max(1) as f64 - 1.,
				failure: Failure::new(
					Code::CheckFailed,
					format!(
						"`{}` holds {} triangles, above {limit}",
						output.file, found.triangles
					),
					part.grid().map_or_else(
						|| {
							format!(
								"raise the limit to {}, or fit a basis with fewer faces",
								found.triangles
							)
						},
						|grid| thinner(&grid, limit, node.level, &node.mesh),
					),
				)
				.step(&node.mesh)
				.field(format!("{at}.maxTriangles"))
				.measured(found.triangles)
				.allowed(json!([0, limit])),
			});
		}
	}

	let Some(size) = output.checks.size_mm else {
		return (checks, misses);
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
		misses.push(Miss {
			excess: miss(worst) / size.target[worst],
			failure: Failure::new(
				Code::CheckFailed,
				format!(
					"`{}` measures {:?} mm, outside {:?} by more than {} mm",
					output.file, found.size_mm, size.target, size.tolerance
				),
				advice::rescale(part, size, found.size_mm, worst),
			)
			.step(&node.mesh)
			.field(format!("{at}.sizeMm"))
			.measured(json!(found.size_mm))
			.allowed(json!(range)),
		});
	}

	(checks, misses)
}

impl Revision {
	/// Every published file with the digest it was recorded with.
	pub fn files(&self) -> impl Iterator<Item = (&str, &str)> {
		let parts = self.outputs.iter().map(|p| (&p.file, &p.sha256));
		let textures = self.textures.iter().map(|t| (&t.file, &t.sha256));
		parts
			.chain(textures)
			.map(|(file, digest)| (file.as_str(), digest.as_str()))
	}

	/// The first name in this record that no run writes into the record of `revision`: that
	/// of another revision, or one that no recipe can give a file. Paths are made of these,
	/// and such a name could lead out of the store.
	pub fn misnamed(&self, revision: &str) -> Option<&str> {
		let parts = self.outputs.iter().map(|p| (&p.file, MODEL_FILE));
		let textures = self.textures.iter().map(|t| (&t.file, TEXTURE_FILE));

		if self.id != revision {
			return Some(&self.id);
		}

		parts
			.chain(textures)
			.find(|(file, extension)| !names_file(file, extension))
			.map(|(file, _)| file.as_str())
	}
}

/// Validates a recipe and its inputs and says what evaluating it would build.
pub fn check(recipe: &Path, choice: Choice) -> Result<Value> {
	let project = Project::load(recipe)?;
	let encoder = project.encoder(choice)?;
	project.plan(encoder.as_ref())?.estimate()
}

/// Evaluates a recipe into a store, alone: a second writer of the same folder waits
/// for this one. On failure `head` and every revision stay as they were, and the
/// failure is kept for `query FOLDER status`.
///
/// With `parent`, the evaluation publishes only if `head` still names that revision,
/// so an edit made from a revision that another edit has replaced is told so.
pub fn run(recipe: &Path, folder: &Path, parent: Option<&str>, choice: Choice) -> Result<Value> {
	let store = Store::create(folder)?;
	let writer = store.lock()?;
	let outcome = transact(recipe, &writer, parent, choice);
	writer.set_last_run(&crate::failure::envelope(&outcome))?;
	outcome
}

fn moved(store: &Path, parent: &str, head: Option<&str>) -> Failure {
	let now = head.map_or_else(|| "nothing".to_owned(), |head| format!("revision {head}"));
	let next = match head {
		Some(head) => format!(
			"read `query {} changes --from {parent}` for what the other edit did, make \
			 your edit to the recipe as it is now, and run it with `--parent {head}`",
			store.display()
		),
		None => "leave `--parent` out: nothing has been published here yet".into(),
	};
	Failure::new(
		Code::ParentMoved,
		format!("`head` names {now}, not the parent `{parent}` that this edit started from"),
		next,
	)
	.measured(json!(head))
	.allowed(parent)
}

fn transact(recipe: &Path, writer: &Writer, parent: Option<&str>, choice: Choice) -> Result<Value> {
	writer.sweep()?;
	let noted: Vec<Remembered> = writer.noted(INPUTS)?.unwrap_or_default();
	let project = Project::recall(recipe, &noted, SystemTime::now())?;
	let seen = project.remembered();

	// A recipe that reads none leaves the notes of another as they are.
	if !seen.is_empty() && !seen.iter().copied().eq(&noted) {
		writer.note(INPUTS, &seen)?;
	}

	let encoder = project.recalled(choice, writer)?;
	project.evaluate(encoder.as_ref(), pins::CURRENT, writer, parent)
}

impl Project {
	/// Builds what the store does not hold and publishes it as one revision. An input
	/// that changed since `load` stops it before any of its pixels are encoded.
	pub fn evaluate(
		&self,
		encoder: Option<&Encoder>,
		pins: Pins,
		writer: &Writer,
		parent: Option<&str>,
	) -> Result<Value> {
		let plan = self.plan_with(encoder, pins)?;
		let before = writer.head()?;
		let current = before.as_ref().map(|head| head.revision.as_str());

		if let Some(parent) = parent
			&& !current.is_some_and(|head| !parent.is_empty() && head.starts_with(parent))
		{
			return Err(moved(writer.root(), parent, current));
		}

		let mut work = Work::default();

		if writer.has(&plan.revision) {
			let record: Revision = writer.record(&plan.revision)?;

			// The name says what the files should be. Only their bytes say what they are.
			for (file, digest) in record.files() {
				writer.verify(&plan.revision, file, digest)?;
			}

			work.reused = plan.built();
		} else {
			let stage = writer.stage()?;
			let (textures, solves) = plan.build(writer, stage.path(), &mut work)?;
			let parts = plan.inspect(stage.path(), &textures)?;
			let pictures = textures.into_iter().map(|(picture, _)| picture);
			let record = plan.record(parts, pictures.collect(), solves.told());
			writer.publish(stage, &plan.revision, &record)?;
		}

		let head = writer.advance(&plan.revision)?;
		let record: Revision = writer.record(&plan.revision)?;
		let mut reply = json!({
			"revision": head.revision,
			"previous": head.previous,
			"unchanged": before.as_ref() == Some(&head),
			"rebuilt": work.rebuilt,
			"reused": work.reused,
			"outputs": record.outputs.iter().map(Part::brief).collect::<Vec<_>>(),
			"folder": writer.folder(&plan.revision),
			"process": {"peakRssKiB": peak_rss_kib(), "encoderProcesses": work.children},
		});

		if !record.solves.is_empty() {
			reply["solves"] = solving::brief(&record.solves);
		}

		Ok(reply)
	}
}

impl Part {
	pub fn brief(&self) -> Value {
		json!({
			"file": self.file,
			"node": self.node,
			"level": self.level,
			"triangles": self.measured.triangles,
			"sizeMm": self.measured.size_mm,
			"outwardShare": self.measured.outward_share,
			"checks": self.checks,
		})
	}
}

/// The most memory this process has held at once, as the kernel counts it. None on a
/// system that does not say.
#[cfg(target_os = "macos")]
pub fn peak_rss_kib() -> Option<u64> {
	use nix::sys::resource::{UsageWho, getrusage};
	// Bytes here, and kibibytes on every other system.
	let bytes = getrusage(UsageWho::RUSAGE_SELF).ok()?.max_rss();
	u64::try_from(bytes / 1024).ok()
}

/// The most memory this process has held at once, as the kernel counts it. None on a
/// system that does not say.
#[cfg(not(target_os = "macos"))]
pub fn peak_rss_kib() -> Option<u64> {
	let status = fs::read_to_string("/proc/self/status").ok()?;
	let line = status
		.lines()
		.find_map(|line| line.strip_prefix("VmHWM:"))?;
	line.trim().strip_suffix("kB")?.trim().parse().ok()
}
