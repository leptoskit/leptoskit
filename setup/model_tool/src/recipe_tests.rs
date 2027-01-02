//! The two fixtures, run through the same commands an agent uses.
#[cfg(unix)]
use crate::seen::Remembered;
use crate::{
	DEFAULT_SEED, FIXED, LEVELS, PIGMENT_FILES, cli,
	codec::{Choice, Codec, Encoder},
	digest::{self, sha256},
	evaluate::{self, MAX_RAY_TESTS, Project},
	failure::{Code, Failure},
	glb, kernel,
	pins::{self, Pin, Pins},
	query::{self, Query},
	recipe::{Op, Recipe},
	session::Session,
	stone,
	store::{REVISIONS_KEPT, Store},
	texture,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
	collections::{BTreeMap, BTreeSet},
	fs,
	path::{Path, PathBuf},
	time::{Duration, SystemTime},
};

pub(crate) const STONE: &str = include_str!("../recipes/beach_stone/recipe.json");
const STONE_LOCK: &str = include_str!("../recipes/beach_stone/inputs.lock.json");
pub(crate) const WALL: &str = include_str!("../recipes/house_wall/recipe.json");
// Two shapes that the fixtures do not show: a closed lathe with a pole at each end,
// and an open arc of a rounded solid.
const SPINDLE: &str = r#"{"version": 1, "steps": [
	{"id": "body", "op": "revolve", "uv": {"origin": [0, 0], "size": [1, 1]}, "profile": {
		"curve": "rows", "levels": [{"segments": 5, "rows": [
			{"radiusM": 0, "heightM": 0, "v": 0}, {"radiusM": 0.3, "heightM": 0.2, "v": 0.4},
			{"radiusM": 0.2, "heightM": 0.7, "v": 0.8}, {"radiusM": 0, "heightM": 1, "v": 1}]}]}},
	{"id": "paint", "op": "material", "name": "paint", "roughness": 0.5}],
	"outputs": [{"file": "spindle.glb", "nodes": [
		{"name": "spindle", "mesh": "body", "material": "paint"}]}]}"#;
const SHELL: &str = r#"{"version": 1, "steps": [
	{"id": "body", "op": "revolve", "uv": {"origin": [0.1, 0.1], "size": [0.5, 0.8]},
		"arcDeg": {"start": 20, "sweep": 200}, "profile": {
		"curve": "superellipse", "wear": 0.7, "taper": 0.2, "halfSizeM": [0.5, 0.25, 0.4],
		"lobes": [{"amplitude": 0.05, "waves": 4, "wave": "sin"}],
		"levels": [{"segments": 6, "sections": 4}]}},
	{"id": "paint", "op": "material", "name": "paint", "roughness": 0.5}],
	"outputs": [{"file": "shell.glb", "nodes": [
		{"name": "shell", "mesh": "body", "material": "paint"}]}]}"#;
const UV1_OFFSET: usize = 48;
/// A cache entry is the digest of its payload, then the payload: a mesh after a
/// prefix of sixteen bytes.
const MESH_IN_ENTRY: usize = digest::BYTES + 16;
const PLANTED: f32 = 0.123;

/// A recipe in a folder of its own, with a store beside it.
pub(crate) struct Bench {
	pub(crate) root: tempfile::TempDir,
}

impl Bench {
	pub(crate) fn new() -> Result<Self> {
		Ok(Self {
			root: tempfile::tempdir()?,
		})
	}

	pub(crate) fn recipe(&self, recipe: &Value) -> Result<PathBuf> {
		let path = self.root.path().join("recipe.json");
		fs::write(&path, recipe.to_string())?;
		Ok(path)
	}

	pub(crate) fn store(&self) -> PathBuf {
		self.root.path().join("store")
	}

	pub(crate) fn run(&self, recipe: &Value) -> std::result::Result<Value, Failure> {
		self.run_from(recipe, None)
	}

	fn run_from(
		&self,
		recipe: &Value,
		parent: Option<&str>,
	) -> std::result::Result<Value, Failure> {
		let path = self.recipe(recipe).expect("a writable scratch folder");
		evaluate::run(&path, &self.store(), parent, Choice::Direct)
	}

	fn run_by(&self, recipe: &Value, choice: Choice) -> std::result::Result<Value, Failure> {
		let path = self.recipe(recipe).expect("a writable scratch folder");
		evaluate::run(&path, &self.store(), None, choice)
	}

	pub(crate) fn ask(&self, query: &Query) -> std::result::Result<Value, Failure> {
		self.ask_about(None, query)
	}

	fn ask_about(
		&self,
		revision: Option<&str>,
		query: &Query,
	) -> std::result::Result<Value, Failure> {
		let mut session = Session::default();
		query::answer(&Store::open(&self.store())?, revision, query, &mut session)
	}

	fn revision(&self, reply: &Value) -> Result<PathBuf> {
		let id = reply["revision"].as_str().context("a revision")?;
		Ok(self.store().join("revisions").join(id))
	}

	// The fixture's generator writes the pixels that the committed lock names.
	pub(crate) fn with_pigment(self) -> Result<Self> {
		fs::write(self.root.path().join("inputs.lock.json"), STONE_LOCK)?;

		for (file, pixels) in PIGMENT_FILES.into_iter().zip(stone::maps(DEFAULT_SEED)) {
			fs::write(self.root.path().join(file), pixels.as_flattened())?;
		}

		Ok(self)
	}
}

pub(crate) fn parsed(text: &str) -> Value {
	serde_json::from_str(text).expect("a fixture is JSON")
}

// The same recipe with its textures taken away, for what has nothing to do with them.
pub(crate) fn untextured(text: &str) -> Value {
	let mut recipe = parsed(text);
	let root = recipe.as_object_mut().expect("an object");
	root.remove("inputs");
	let steps = root["steps"].as_array_mut().expect("steps");
	steps.retain(|step| step["op"] != "texture");

	for step in steps {
		for slot in ["colour", "normal", "visibility"] {
			step.as_object_mut().expect("a step").remove(slot);
		}
	}

	recipe
}

pub(crate) fn files(folder: &Path) -> Result<BTreeMap<PathBuf, String>> {
	let mut found = BTreeMap::new();

	for entry in fs::read_dir(folder)? {
		let path = entry?.path();

		if path.is_dir() {
			found.extend(files(&path)?);
		} else {
			found.insert(path.clone(), sha256(&fs::read(path)?));
		}
	}

	Ok(found)
}

// Changes one number in every cached mesh, under the digest that vouches for it: what
// other code would have left there under the same names.
fn plant(cache: &Path) -> Result<()> {
	let marked = PLANTED.to_le_bytes();

	for path in files(cache)?.into_keys() {
		let mut bytes = fs::read(&path)?;
		let uv1 = MESH_IN_ENTRY + UV1_OFFSET;
		ensure!(bytes[uv1..uv1 + 4] != marked, "the mark must be new");
		bytes[uv1..uv1 + 4].copy_from_slice(&marked);
		let vouched = digest::raw(&bytes[digest::BYTES..]);
		bytes[..digest::BYTES].copy_from_slice(&vouched);
		fs::write(path, bytes)?;
	}

	Ok(())
}

// Whether a published model holds the number that `plant` left.
fn is_planted(model: &[u8]) -> Result<bool> {
	let json_bytes = u32::from_le_bytes(model[12..16].try_into()?) as usize;
	let uv1 = 20 + json_bytes + 8 + UV1_OFFSET;
	Ok(model[uv1..uv1 + 4] == PLANTED.to_le_bytes())
}

// What a reader of the store can reach: the pointer and every published revision.
pub(crate) fn published(store: &Path) -> Result<BTreeMap<PathBuf, String>> {
	let mut found = files(&store.join("revisions"))?;
	found.insert(
		"head.json".into(),
		sha256(&fs::read(store.join("head.json"))?),
	);
	Ok(found)
}

pub(crate) fn refused(recipe: &Value) -> Failure {
	Recipe::parse(&recipe.to_string()).expect_err("the recipe must be refused")
}

fn node(recipe: &mut Value, output: usize) -> &mut Value {
	&mut recipe["outputs"][output]["nodes"][0]
}

// The record of a revision that published no file, as a run writes one.
fn bare_record(revision: &str) -> Value {
	json!({
		"revision": revision,
		"tool": {"name": "test", "version": "0", "operations": {}},
		"codec": null,
		"recipe": {},
		"inputs": {},
		"results": {},
		"outputs": [],
		"textures": [],
	})
}

fn names(folder: &Path) -> Result<BTreeSet<String>> {
	let mut found = BTreeSet::new();

	for entry in fs::read_dir(folder)? {
		found.insert(entry?.file_name().to_string_lossy().into_owned());
	}

	Ok(found)
}

// A program named as the encoder is, that says and does what the script tells it.
#[cfg(unix)]
fn program(folder: &Path, script: &str) -> Result<Encoder> {
	use std::os::unix::fs::PermissionsExt;
	fs::create_dir_all(folder)?;
	let path = folder.join(texture::ENCODER);
	fs::write(&path, script)?;
	fs::set_permissions(&path, fs::Permissions::from_mode(0o755))?;
	Ok(Encoder::find_in(folder.as_os_str())?)
}

#[test]
fn stone_recipe_gives_the_models_of_the_fixed_command() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let project = Project::load(&bench.recipe(&parsed(STONE))?)?;

	for (part, (file, segments, sections, _)) in project.recipe.resolve()?.iter().zip(LEVELS) {
		let fixed = glb::encode(&kernel::rings(segments, sections, stone::point)?);
		let model = evaluate::model(
			part,
			&evaluate::buffers(part, part.shape.revolve().context("a revolve")?)?,
		);
		assert_eq!(part.output.file, file);
		assert_eq!(sha256(&model), sha256(&fixed), "{file} differs");
	}

	Ok(())
}

#[test]
fn stone_recipe_gives_the_five_files_of_the_fixed_command() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let fixed = bench.root.path().join("fixed");
	crate::export(&fixed, DEFAULT_SEED)?;
	let estimate = evaluate::check(&bench.recipe(&parsed(STONE))?, Choice::Direct)?;
	assert_eq!(estimate["meshes"][0]["triangles"], 1496);
	assert_eq!(estimate["textures"][2]["width"], 256);
	let reply = bench.run(&parsed(STONE))?;
	assert_eq!(reply["revision"], estimate["revision"]);
	let folder = bench.revision(&reply)?;
	let names = LEVELS.map(|level| level.0).into_iter();

	for file in names.chain(texture::MAPS.map(texture::Map::name)) {
		let (ours, theirs) = (fs::read(folder.join(file))?, fs::read(fixed.join(file))?);
		println!("{}  {file}", sha256(&ours));
		ensure!(ours == theirs, "{file} differs from the fixed command");
	}

	assert_eq!(files(&folder)?.len(), 6, "five files and the record");
	Ok(())
}

// The digest of everything an operation writes for the pinned shapes, in the order
// that `pins.rs` lists them: mesh buffers, mips, texture files, models.
fn written() -> Result<[Vec<String>; 4]> {
	let bench = Bench::new()?.with_pigment()?;
	let (mut buffers, mut models) = (Vec::new(), Vec::new());
	let (mut mips, mut encoded) = (Vec::new(), Vec::new());

	for text in [STONE, WALL, SPINDLE, SHELL] {
		let project = Project::load(&bench.recipe(&parsed(text))?)?;

		for part in project.recipe.resolve()? {
			let made = evaluate::buffers(&part, part.shape.revolve().context("a revolve")?)?;
			buffers.push(sha256(&made.to_bytes()));
			models.push(sha256(&evaluate::model(&part, &made)));
		}

		for step in &project.recipe.steps {
			let Op::Texture(texture) = &step.op else {
				continue;
			};
			let size = project.texture_size(texture)?;
			let pixels = project.pixels(texture)?;
			let map = evaluate::map(texture.encoding);
			let levels = map.levels(&pixels, size);
			let all: Vec<_> = levels.iter().flat_map(|level| &level.pixels).collect();
			let all: Vec<u8> = all.into_iter().flatten().copied().collect();
			mips.push(sha256(&all));
			encoded.push(sha256(&map.direct(&pixels, size)?));
		}
	}

	Ok([buffers, mips, encoded, models])
}

// Fails on any change to the bytes an operation writes. Do not edit this test to pass
// it: renew the digests in `pins.rs`, which names every cached result afresh.
#[test]
fn operations_write_what_their_pins_say() -> Result<()> {
	let [buffers, mips, encoded, models] = written()?;
	let solved = crate::repro::evaluate_suite()?.pins;

	for (name, pin, found) in [
		("REVOLVE", &pins::REVOLVE, buffers),
		("FIT", &pins::FIT, solved.fit),
		("WARP", &pins::WARP, solved.warp),
		("TEXTURE", &pins::TEXTURE, mips),
		("DIRECT", &pins::DIRECT, encoded),
		("GLB", &pins::GLB, models),
	] {
		let found: Vec<_> = found.iter().map(String::as_str).collect();
		assert_eq!(
			pin.digests, found,
			"the bytes of pins::{name} moved. Renew its digests with the list on the right, and \
			 raise its version if a caller could tell the difference"
		);
	}

	Ok(())
}

// The pin is in the name. Were it only beside it, a renewed pin would leave every
// cached result and every published revision answering to the name it had before.
#[test]
fn a_renewed_pin_renames_what_it_pins() -> Result<()> {
	// The same version with other digests, and the same digests at another version:
	// a name has to move with either, so the whole pin has to be in it.
	const fn moved(pin: &Pin) -> Pin {
		Pin {
			version: pin.version,
			digests: &["what the fixtures hash to after a change"],
		}
	}
	const fn raised(pin: &Pin) -> Pin {
		Pin {
			version: pin.version + 1,
			digests: pin.digests,
		}
	}
	static REVOLVE: [Pin; 2] = [moved(&pins::REVOLVE), raised(&pins::REVOLVE)];
	static TEXTURE: [Pin; 2] = [moved(&pins::TEXTURE), raised(&pins::TEXTURE)];
	static GLB: [Pin; 2] = [moved(&pins::GLB), raised(&pins::GLB)];
	let bench = Bench::new()?;
	let project = Project::load(&bench.recipe(&untextured(WALL))?)?;
	let now = project.plan(None)?;

	for revolve in &REVOLVE {
		let kernel = project.plan_with(
			None,
			Pins {
				revolve,
				..pins::CURRENT
			},
		)?;
		assert_ne!(kernel.results["earth[0]"], now.results["earth[0]"]);
		assert_ne!(kernel.results["earth[1]"], now.results["earth[1]"]);
		assert_eq!(kernel.results["plaster"], now.results["plaster"]);
		assert_ne!(kernel.revision, now.revision);
	}

	// The file writer changes no step result, and every file.
	for glb in &GLB {
		let writer = project.plan_with(
			None,
			Pins {
				glb,
				..pins::CURRENT
			},
		)?;
		assert_eq!(writer.results, now.results);
		assert_ne!(writer.revision, now.revision);
	}

	let encoder = Encoder {
		codec: Codec {
			encoder: "an encoder".into(),
			identity: "one build of it".into(),
		},
		program: Some(PathBuf::new()),
	};
	let project = Project::load(&bench.recipe(&parsed(WALL))?)?;
	let now = project.plan(Some(&encoder))?;

	for texture in &TEXTURE {
		let mips = project.plan_with(
			Some(&encoder),
			Pins {
				texture,
				..pins::CURRENT
			},
		)?;
		assert_ne!(mips.results["visibility"], now.results["visibility"]);
		assert_ne!(mips.results["plaster"], now.results["plaster"]);
		assert_eq!(mips.results["earth[0]"], now.results["earth[0]"]);
		assert_ne!(mips.revision, now.revision);
	}

	Ok(())
}

// The pins guard the sources, not a run. Until a changed operation has its pin renewed,
// a store filled by the code before it serves that code's results, whatever the code is
// now. A fresh store is right before the renewal, and the old one is right after it.
#[test]
fn an_old_store_is_stale_until_the_pin_is_renewed() -> Result<()> {
	static RENEWED: Pin = Pin {
		version: pins::REVOLVE.version,
		digests: &["what the fixtures hash to after the change"],
	};
	let renewed = Pins {
		revolve: &RENEWED,
		..pins::CURRENT
	};
	let models = |folder: &Path| -> Result<Vec<Vec<u8>>> {
		let mut models = Vec::new();

		for path in files(folder)?.into_keys() {
			if path.extension().is_some_and(|extension| extension == "glb") {
				models.push(fs::read(path)?);
			}
		}

		assert_eq!(models.len(), 2);
		Ok(models)
	};
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	bench.run(&recipe)?;
	plant(&bench.store().join("cache"))?;
	recipe["steps"][1]["roughness"] = json!(0.5);

	// Not renewed yet: the edit takes what the other code left.
	let stale = bench.run(&recipe)?;
	assert_eq!(stale["reused"], json!(["earth[0]", "earth[1]"]));

	for model in models(&bench.revision(&stale)?)? {
		assert!(
			is_planted(&model)?,
			"a limit that the readme tells of is gone"
		);
	}

	// Under the same pins, a fresh store holds only what this code builds.
	let fresh = Bench::new()?;
	let reply = fresh.run(&recipe)?;
	assert_eq!(reply["revision"], stale["revision"]);
	assert_eq!(reply["rebuilt"], json!(["earth[0]", "earth[1]"]));
	let right = models(&fresh.revision(&reply)?)?;

	for model in &right {
		assert!(!is_planted(model)?);
	}

	// Renewed: the old store builds it all again, and its old results stay unused.
	let project = Project::load(&bench.recipe(&recipe)?)?;
	let store = Store::open(&bench.store())?;
	let reply = project.evaluate(None, renewed, &store.lock()?, None)?;
	assert_ne!(reply["revision"], stale["revision"]);
	assert_eq!(reply["rebuilt"], json!(["earth[0]", "earth[1]"]));
	assert_eq!(reply["reused"], json!([]));
	assert!(
		models(&bench.revision(&reply)?)? == right,
		"a renewed store and a fresh one differ"
	);
	Ok(())
}

// Two programs of one name, or one program behind a wrapper that changes an option,
// write different bytes. The name of a result has to tell them apart.
#[cfg(unix)]
#[test]
fn another_encoder_is_another_revision() -> Result<()> {
	let bench = Bench::new()?;
	let root = bench.root.path();
	let plain = program(&root.join("plain"), "#!/bin/sh\nexec /opt/ktx \"$@\"\n")?;
	let tuned = program(
		&root.join("tuned"),
		"#!/bin/sh\nexec /opt/ktx \"$@\" --uastc-quality 4\n",
	)?;
	let moved = program(&root.join("moved"), "#!/bin/sh\nexec /opt/ktx \"$@\"\n")?;
	assert!(plain.codec.identity.starts_with("sha256:"), "{plain:?}");
	assert_ne!(plain.codec, tuned.codec);
	assert_eq!(plain.codec, moved.codec, "the same bytes in another place");
	assert_eq!(
		plain.program,
		Some(root.join("plain").join(texture::ENCODER))
	);

	let project = Project::load(&bench.recipe(&parsed(WALL))?)?;
	let (first, second) = (project.plan(Some(&plain))?, project.plan(Some(&tuned))?);
	assert_ne!(first.results["visibility"], second.results["visibility"]);
	assert_ne!(first.revision, second.revision);
	assert_eq!(first.results["earth[0]"], second.results["earth[0]"]);
	assert_eq!(first.revision, project.plan(Some(&moved))?.revision);

	// A file of that name that cannot be started is not the encoder.
	let idle = root.join("idle");
	fs::create_dir_all(&idle)?;
	fs::write(idle.join(texture::ENCODER), "not a program")?;
	let mut search = idle.as_os_str().to_owned();
	search.push(":");
	search.push(root.join("tuned"));
	assert_eq!(Encoder::find_in(&search)?.codec, tuned.codec);
	let failure = Encoder::find_in(idle.as_os_str()).expect_err("no encoder");
	assert_eq!(failure.detail().code, Code::CodecFailed);

	// Without an encoder a texture has no name, so the recipe has no revision.
	let failure = project
		.plan(None)
		.err()
		.context("a plan without an encoder")?;
	assert_eq!(failure.detail().code, Code::CodecFailed);
	assert!(
		Project::load(&bench.recipe(&untextured(WALL))?)?
			.encoder(Choice::Libktx)?
			.is_none()
	);
	Ok(())
}

// The digest of the encoder is remembered, so that a small edit does not pay for it
// again. What is remembered holds only while the file stands still, and a rewrite that
// keeps the length and puts the modification time back is still a rewrite.
#[cfg(unix)]
#[test]
fn a_remembered_encoder_is_digested_again_when_it_changes() -> Result<()> {
	let bench = Bench::new()?;
	let folder = bench.root.path().join("bin");
	let first = program(&folder, "#!/bin/sh\nexit 0\n")?;
	let search = folder.as_os_str();
	let now = SystemTime::now();
	let later = now + Duration::from_mins(1);

	// A file this new could be written again within the same tick of its clock.
	let (found, fresh) = Encoder::recall_in(search, None, now)?;
	assert_eq!(found.codec, first.codec);
	assert_eq!(fresh, None);
	let (found, remembered) = Encoder::recall_in(search, None, later)?;
	assert_eq!(found.codec, first.codec);
	let remembered = remembered.context("a settled program is remembered")?;

	// While the file stands still, the digest is not taken: a mark planted in what was
	// remembered comes back, and there is no other road for it.
	let mut marked = json!(remembered);
	marked["identity"] = json!("sha256:planted");
	let marked: Remembered = serde_json::from_value(marked)?;
	let (found, kept) = Encoder::recall_in(search, Some(&marked), later)?;
	assert_eq!(found.codec.identity, "sha256:planted");
	assert_eq!(kept.as_ref(), Some(&marked));

	// Other bytes of the same length in the same file, with its old modification time.
	let path = folder.join(texture::ENCODER);
	let modified = fs::metadata(&path)?.modified()?;
	std::thread::sleep(Duration::from_millis(20));
	fs::write(&path, "#!/bin/sh\nexit 1\n")?;
	fs::File::options()
		.write(true)
		.open(&path)?
		.set_modified(modified)?;
	assert_eq!(fs::metadata(&path)?.modified()?, modified);
	let (found, renewed) = Encoder::recall_in(search, Some(&marked), later)?;
	assert_eq!(
		found.codec.identity,
		format!("sha256:{}", sha256(b"#!/bin/sh\nexit 1\n"))
	);
	assert_ne!(renewed.as_ref(), Some(&marked));
	Ok(())
}

// A reply is one JSON object on standard output. An encoder that inherits that stream
// writes into it, so what it says is caught and carried in the failure.
#[cfg(unix)]
#[test]
fn what_the_encoder_says_is_quoted_not_printed() -> Result<()> {
	let bench = Bench::new()?;
	let script =
		"#!/bin/sh\necho 'written to standard output'\necho 'the pixels are refused' >&2\nexit 3\n";
	let encoder = program(&bench.root.path().join("loud"), script)?;
	let error = texture::Map::Visibility
		.with_program(
			&encoder.program.context("a program")?,
			bench.root.path(),
			&[[0; 3]; 4],
			[2, 2],
		)
		.expect_err("an encoder that fails");
	let said = format!("{error:#}");
	assert!(said.contains("the pixels are refused"), "{said}");
	assert!(said.contains("written to standard output"), "{said}");
	Ok(())
}

#[test]
fn wall_is_an_open_arc_of_the_same_operation() -> Result<()> {
	let bench = Bench::new()?;
	let reply = bench.run(&untextured(WALL))?;
	assert_eq!(reply["outputs"][0]["outwardShare"], 1.0);
	let parts = bench.ask(&Query::Measure {
		part: "house_wall_right".into(),
	})?;

	// Triangles, points, and the edges of two rims and two ends.
	for (part, [triangles, points, open]) in parts["parts"]
		.as_array()
		.context("parts")?
		.iter()
		.zip([[220, 138, 54], [60, 44, 26]])
	{
		assert_eq!(part["triangles"], triangles);
		assert_eq!(part["points"], points);
		assert_eq!(part["sizeMm"], json!([1980.0, 2750.0, 3960.0]));
		assert_eq!(part["tangledEdges"], 0);
		assert_eq!(part["boundaryEdges"], open);
		assert_eq!(
			part["volumeM3"],
			Value::Null,
			"an open surface encloses nothing"
		);
	}

	let cut = bench.ask(&Query::Section {
		part: "house_wall_right.glb".into(),
		axis: 1,
		at_mm: 1000.,
	})?;
	// The plane crosses both triangles of each of the 22 quads, and the arc has two ends.
	assert_eq!(cut["sections"][0]["openEnds"], 2);
	assert_eq!(cut["sections"][0]["segments"], 44);
	Ok(())
}

// The lowest and the highest plane that touch a part cut it in its rim, and a plane
// through a pole in a point. Only a plane that misses is refused, with the range.
#[test]
fn a_section_reaches_both_ends_of_a_part() -> Result<()> {
	let bench = Bench::new()?;
	bench.run(&untextured(WALL))?;
	let section = |part: &str, axis: usize, at_mm: f64| {
		bench.ask(&Query::Section {
			part: part.into(),
			axis,
			at_mm,
		})
	};

	for at_mm in [0., 2750.] {
		let cut = section("house_wall_right.glb", 1, at_mm)?;
		let rim = &cut["sections"][0];
		assert_eq!(rim["segments"], 22, "one edge of each quad at {at_mm} mm");
		assert_eq!(rim["openEnds"], 2);
		let width = rim["xMm"][1].as_f64().context("x")? - rim["xMm"][0].as_f64().context("x")?;
		let radius = if at_mm == 0. { 1980. } else { 1560. };
		assert!((width - radius).abs() < 0.5, "{width}");
	}

	let failure = section("house_wall_right.glb", 1, 2750.5).expect_err("above the wall");
	assert_eq!(failure.detail().code, Code::LimitExceeded);
	assert_eq!(failure.detail().field.as_deref(), Some("at-mm"));
	assert_eq!(failure.detail().allowed, Some(json!([0.0, 2750.0])));

	let solid = Bench::new()?;
	solid.run(&parsed(SPINDLE))?;
	let tip = solid.ask(&Query::Section {
		part: "spindle".into(),
		axis: 1,
		at_mm: 0.,
	})?;
	assert_eq!(tip["sections"][0]["segments"], 0);
	assert_eq!(tip["sections"][0]["lengthMm"], 0.0);
	assert_eq!(tip["sections"][0]["xMm"], json!([0.0, 0.0]));
	Ok(())
}

#[test]
fn wall_fixture_publishes_with_its_visibility_ramp() -> Result<()> {
	let bench = Bench::new()?;
	let reply = bench.run(&parsed(WALL))?;
	let results = json!(["visibility", "earth[0]", "earth[1]"]);
	assert_eq!(reply["rebuilt"], results);
	assert_eq!(reply["process"]["encoderProcesses"], 0);
	let budget = bench.ask(&Query::Budget)?;
	assert_eq!(budget["withinBudget"], true);
	assert_eq!(budget["textures"][0]["file"], "prop_visibility.ktx2");
	let summary = bench.ask(&Query::Summary)?;
	assert_eq!(summary["codec"], json!(Encoder::direct().codec));

	let mut recipe = parsed(WALL);
	recipe["steps"][2]["roughness"] = json!(0.5);
	assert_eq!(bench.run(&recipe)?["reused"], results);
	Ok(())
}

// Whoever wants to hold the two encoders against each other gets both from one store, each
// under its own names.
#[test]
#[ignore = "requires KTX-Software 4.4.2 on PATH"]
fn the_encoder_of_ktx_software_is_there_for_the_asking() -> Result<()> {
	let bench = Bench::new()?;
	let wall = parsed(WALL);
	let direct = bench.run(&wall)?;
	let other = bench.run_by(&wall, Choice::Libktx)?;
	assert_ne!(other["revision"], direct["revision"]);
	assert_eq!(other["rebuilt"], json!(["visibility"]));
	assert_eq!(other["process"]["encoderProcesses"], 3);
	let codec = bench.ask(&Query::Summary)?["codec"].clone();
	assert_eq!(codec, json!(Encoder::find()?.codec));
	let changes = bench.ask(&Query::Changes { from: None })?;
	assert_eq!(changes["files"]["changed"], json!(["prop_visibility.ktx2"]));

	// The store noted the digest, and the next run names its textures by that note.
	let noted: Value = serde_json::from_slice(&fs::read(bench.store().join("encoder.json"))?)?;
	assert_eq!(noted["identity"], codec["identity"]);
	let mut recipe = wall.clone();
	recipe["steps"][2]["roughness"] = json!(0.5);
	let edited = bench.run_by(&recipe, Choice::Libktx)?;
	assert_eq!(edited["rebuilt"], json!([]));
	assert_eq!(bench.run(&wall)?["revision"], direct["revision"]);
	Ok(())
}

// An unpacked release and a Nix profile keep the library of `ktx` in a folder where a
// system does not look by itself.
#[cfg(unix)]
#[test]
fn a_program_finds_the_library_that_came_with_it() -> Result<()> {
	let bench = Bench::new()?;
	let root = bench.root.path().canonicalize()?;
	let says = "#!/bin/sh\necho \"$LD_LIBRARY_PATH\"\n";
	let release = root.join("release");
	let encoder = program(&release.join("bin"), says)?;
	let path = encoder.program.context("a program")?;
	let told = |path: &Path| -> Result<Vec<PathBuf>> {
		let said = String::from_utf8(crate::codec::start(path).output()?.stdout)?;
		let folders = std::env::split_paths(said.trim_end());
		Ok(folders
			.filter_map(|folder| folder.canonicalize().ok())
			.collect())
	};
	let library = release.join("lib");
	fs::create_dir(&library)?;
	assert!(
		!told(&path)?.contains(&library),
		"a folder without a libktx"
	);
	fs::write(library.join("libktx.so.0"), "a library")?;
	assert!(told(&path)?.contains(&library));

	// A profile is a folder of links to the files of the release.
	let profile = root.join("profile");
	fs::create_dir(&profile)?;
	std::os::unix::fs::symlink(&path, profile.join(texture::ENCODER))?;
	assert!(told(&profile.join(texture::ENCODER))?.contains(&library));
	Ok(())
}

// A revision records everything that decided it, so a change of one pixel shows as the
// edit it is, and rebuilds the one texture that reads it.
#[test]
fn a_changed_input_is_an_edit() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	bench.run(&parsed(STONE))?;
	let summary = bench.ask(&Query::Summary)?;
	let lock = parsed(STONE_LOCK);
	let locked = &lock["inputs"]["pigmentColour"]["sha256"];
	assert_eq!(&summary["inputs"]["pigmentColour"]["sha256"], locked);
	assert_eq!(summary["inputs"]["pigmentNormal"]["width"], 512);

	let pigment = bench.root.path().join(PIGMENT_FILES[0]);
	let mut pixels = fs::read(&pigment)?;
	pixels[0] ^= 1;
	fs::write(&pigment, &pixels)?;
	let mut lock = lock.clone();
	lock["inputs"]["pigmentColour"]["sha256"] = json!(sha256(&pixels));
	fs::write(bench.root.path().join("inputs.lock.json"), lock.to_string())?;
	let reply = bench.run(&parsed(STONE))?;
	assert_eq!(reply["rebuilt"], json!(["colour"]));
	let changes = bench.ask(&Query::Changes { from: None })?;
	assert_eq!(
		changes["edits"],
		json!([{
			"path": "/locked/pigmentColour/sha256", "from": locked, "to": sha256(&pixels)
		}])
	);
	assert_eq!(changes["results"]["changed"], json!(["colour", "skin"]));
	assert_eq!(
		changes["files"]["changed"],
		json!(["beach_stone_colour.ktx2"])
	);
	Ok(())
}

#[test]
fn closed_solid_has_no_open_edge() -> Result<()> {
	let bench = Bench::new()?;
	bench.run(&untextured(STONE))?;
	let parts = bench.ask(&Query::Measure {
		part: "beach_stone".into(),
	})?;

	for (part, triangles) in parts["parts"]
		.as_array()
		.context("parts")?
		.iter()
		.zip([1496, 196])
	{
		assert_eq!(part["triangles"], triangles);
		assert_eq!(part["boundaryEdges"], 0);
		assert_eq!(part["tangledEdges"], 0);
		assert_eq!(part["outwardShare"], 1.0);
		// Less than the box around it, and more than half of the ellipsoid inside that.
		let volume = part["volumeM3"].as_f64().context("a closed solid")?;
		assert!((0.00005..0.00015).contains(&volume), "{volume}");
	}

	let cut = bench.ask(&Query::Section {
		part: "beach_stone.glb".into(),
		axis: 1,
		at_mm: 0.,
	})?;
	let outline = &cut["sections"][0];
	assert_eq!(outline["openEnds"], 0);
	assert_eq!(outline["segments"], 68);
	let width =
		outline["xMm"][1].as_f64().context("x")? - outline["xMm"][0].as_f64().context("x")?;
	assert!((width - 82.).abs() < 1., "{width}");
	Ok(())
}

// Rows run bottom to top for a surface seen from outside. Listed the other way they
// build the same points facing the axis, which is a valid surface and says so.
#[test]
fn the_order_of_rows_decides_the_front() -> Result<()> {
	let reversed = |text: &str| {
		let mut recipe = untextured(text);
		let levels = recipe["steps"][0]["profile"]["levels"]
			.as_array_mut()
			.expect("levels");

		for level in levels {
			level["rows"].as_array_mut().expect("rows").reverse();
		}

		recipe
	};
	let bench = Bench::new()?;
	let reply = bench.run(&reversed(WALL))?;
	assert_eq!(reply["outputs"][0]["outwardShare"], 0.0);
	assert_eq!(
		reply["outputs"][0]["sizeMm"],
		json!([1980.0, 2750.0, 3960.0])
	);
	let measured = bench.ask(&Query::Measure {
		part: "house_wall_right.glb".into(),
	})?;
	assert_eq!(measured["parts"][0]["outwardShare"], 0.0);

	let volume = |recipe: &Value| -> Result<f64> {
		let bench = Bench::new()?;
		bench.run(recipe)?;
		let measured = bench.ask(&Query::Measure {
			part: "spindle".into(),
		})?;
		measured["parts"][0]["volumeM3"]
			.as_f64()
			.context("a volume")
	};
	let outside = volume(&parsed(SPINDLE))?;
	assert!(outside > 0.05, "{outside}");
	let inside = volume(&reversed(SPINDLE))?;
	assert!(
		(inside + outside).abs() < 1e-12,
		"{inside} inside out, {outside} outside"
	);

	let told = crate::describe::answer(Some("revolve"), &[])?;
	let facing = told["facing"].as_str().context("the rule")?;
	assert!(
		facing.contains("bottom to top face away from the axis"),
		"{facing}"
	);
	Ok(())
}

#[test]
fn failed_edit_leaves_the_previous_revision_untouched() -> Result<()> {
	let bench = Bench::new()?;
	let good = untextured(WALL);
	let first = bench.run(&good)?;
	let before = published(&bench.store())?;

	// Refused while reading: nothing is built.
	let mut typo = good.clone();
	typo["steps"][0]["arcDegrees"] = json!({"start": 0, "sweep": 90});
	let failure = bench.run(&typo).expect_err("an unknown field");
	assert_eq!(failure.detail().code, Code::InvalidRecipe);
	assert_eq!(failure.detail().step.as_deref(), Some("earth"));
	assert_eq!(
		failure.detail().field.as_deref(),
		Some("steps[0].arcDegrees")
	);
	assert!(
		failure
			.detail()
			.message
			.contains("unknown field `arcDegrees`")
	);
	assert_eq!(published(&bench.store())?, before);

	// Refused after both files were built and reloaded: nothing is published.
	let mut tall = good.clone();
	tall["steps"][0]["profile"]["levels"][1]["rows"][3]["heightM"] = json!(3.1);
	let failure = bench.run(&tall).expect_err("the coarse level is too tall");
	let detail = failure.detail();
	assert_eq!(detail.code, Code::CheckFailed);
	assert_eq!(detail.step.as_deref(), Some("earth"));
	assert_eq!(detail.field.as_deref(), Some("outputs[1].checks.sizeMm"));
	assert_eq!(detail.measured, Some(json!([1980.0, 3100.0, 3960.0])));
	assert_eq!(
		detail.next,
		"multiply every `heightM` in level 1 of step `earth` by 0.887 and write each product \
		 to 3 decimals"
	);
	assert_eq!(published(&bench.store())?, before);
	let leftovers: Vec<_> = names(&bench.store())?
		.into_iter()
		.filter(|name| name.starts_with("stage-"))
		.collect();
	assert!(leftovers.is_empty(), "{leftovers:?}");

	// The failure is on record, and questions still reach the good revision.
	let status = bench.ask(&Query::Status)?;
	assert_eq!(status["head"]["revision"], first["revision"]);
	assert_eq!(status["lastRun"]["ok"], false);
	assert_eq!(
		status["lastRun"]["error"]["field"],
		"outputs[1].checks.sizeMm"
	);
	let parts = bench.ask(&Query::Measure {
		part: "house_wall_right_lod1.glb".into(),
	})?;
	assert_eq!(parts["parts"][0]["sizeMm"], json!([1980.0, 2750.0, 3960.0]));

	// The good recipe again is the same revision, and nothing is rebuilt for it.
	let again = bench.run(&good)?;
	assert_eq!(again["revision"], first["revision"]);
	assert_eq!(again["unchanged"], true);
	assert_eq!(published(&bench.store())?, before);

	// The folder has one status, whichever revision a caller names.
	let failure = bench
		.ask_about(first["revision"].as_str(), &Query::Status)
		.expect_err("a revision that status would ignore");
	assert_eq!(failure.detail().code, Code::Usage);
	Ok(())
}

// Mark the cached geometry, then change only the material. The mark can reach the
// new file by one road: the evaluation reused the cache instead of building again.
#[test]
fn changed_material_reuses_cached_geometry() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	let first = bench.run(&recipe)?;
	assert_eq!(first["rebuilt"], json!(["earth[0]", "earth[1]"]));
	plant(&bench.store().join("cache"))?;

	recipe["steps"][1]["roughness"] = json!(0.5);
	let second = bench.run(&recipe)?;
	assert_ne!(second["revision"], first["revision"]);
	assert_eq!(second["rebuilt"], json!([]));
	assert_eq!(second["reused"], json!(["earth[0]", "earth[1]"]));
	let folder = bench.revision(&second)?;

	for part in second["outputs"].as_array().context("outputs")? {
		let model = fs::read(folder.join(part["file"].as_str().context("file")?))?;
		assert!(is_planted(&model)?, "{} was rebuilt", part["file"]);
		let json_bytes = u32::from_le_bytes(model[12..16].try_into()?) as usize;
		let text = std::str::from_utf8(&model[20..20 + json_bytes])?;
		assert!(text.contains("\"roughnessFactor\":0.5"));
	}

	let changes = bench.ask(&Query::Changes { from: None })?;
	assert_eq!(
		changes["edits"],
		json!([{"path": "/steps/plaster/roughness", "from": 0.93, "to": 0.5}])
	);
	assert_eq!(changes["results"]["kept"], json!(["earth[0]", "earth[1]"]));
	assert_eq!(changes["results"]["changed"], json!(["plaster"]));

	// A changed shape is rebuilt, and the mark is gone from that level only.
	recipe["steps"][0]["profile"]["levels"][0]["segments"] = json!(20);
	let third = bench.run(&recipe)?;
	assert_eq!(third["rebuilt"], json!(["earth[0]"]));
	assert_eq!(third["reused"], json!(["earth[1]"]));
	Ok(())
}

#[test]
fn changes_name_the_edit_and_what_it_rebuilt() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(STONE);
	bench.run(&recipe)?;
	recipe["steps"][0]["profile"]["wear"] = json!(0.8);
	let second = bench.run(&recipe)?;
	assert_eq!(second["rebuilt"], json!(["pebble[0]", "pebble[1]"]));
	let changes = bench.ask(&Query::Changes { from: None })?;
	assert_eq!(
		changes["edits"],
		json!([{"path": "/steps/pebble/profile/wear", "from": 0.81, "to": 0.8}])
	);
	assert_eq!(
		changes["results"],
		json!({
			"added": [], "changed": ["pebble[0]", "pebble[1]"], "kept": ["skin"], "removed": []
		})
	);
	assert_eq!(
		changes["files"]["changed"],
		json!(["beach_stone.glb", "beach_stone_lod1.glb"])
	);
	// A softer outline moves the surface by microns: the area, the volume and the exact
	// bounds change, while the counts and the size to a tenth of a millimetre stay.
	let moved = &changes["measures"][0];
	assert_eq!(moved["file"], "beach_stone.glb");
	let names: Vec<_> = moved.as_object().context("a measure")?.keys().collect();
	assert_eq!(names, ["areaM2", "boundsM", "file", "volumeM3"]);
	assert!(moved["areaM2"][0].as_f64() < moved["areaM2"][1].as_f64());
	Ok(())
}

// An edit keeps its path when a step is added in front of it, a file that lost its
// name is listed under the name it had, and a revision that is not current is
// compared only with one that the caller names.
#[test]
fn changes_follow_steps_by_name_and_files_by_what_became_of_them() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	let first = bench.run(&recipe)?;

	let lime = json!({"id": "lime", "op": "material", "name": "lime", "roughness": 0.8});
	recipe["steps"]
		.as_array_mut()
		.context("steps")?
		.insert(0, lime);
	node(&mut recipe, 1)["material"] = json!("lime");
	let second = bench.run(&recipe)?;
	let changes = bench.ask(&Query::Changes { from: None })?;
	let paths: Vec<_> = changes["edits"]
		.as_array()
		.context("edits")?
		.iter()
		.filter_map(|edit| edit["path"].as_str())
		.collect();
	assert_eq!(
		paths,
		[
			"/outputs/house_wall_right_lod1.glb/nodes/0/material",
			"/steps",
			"/steps/lime/name",
			"/steps/lime/op",
			"/steps/lime/roughness",
		]
	);
	assert_eq!(
		changes["edits"][1],
		json!({
			"path": "/steps", "from": ["earth", "plaster"], "to": ["lime", "earth", "plaster"]
		})
	);
	assert_eq!(changes["results"]["added"], json!(["lime"]));

	recipe["outputs"][1]["file"] = json!("house_wall_far.glb");
	bench.run(&recipe)?;
	let changes = bench.ask(&Query::Changes { from: None })?;
	assert_eq!(
		changes["files"]["removed"],
		json!(["house_wall_right_lod1.glb"])
	);
	assert_eq!(changes["files"]["added"], json!(["house_wall_far.glb"]));
	assert_eq!(changes["files"]["changed"], json!([]));

	let (first, second) = (first["revision"].as_str(), second["revision"].as_str());
	let failure = bench
		.ask_about(second, &Query::Changes { from: None })
		.expect_err("a revision that is not current has no known parent");
	assert_eq!(failure.detail().code, Code::UnknownRevision);
	assert!(
		failure.detail().next.contains("--from REVISION"),
		"{failure}"
	);
	let from = first.map(str::to_owned);
	let named = bench.ask_about(second, &Query::Changes { from })?;
	assert_eq!(named["from"], json!(first));
	assert_eq!(named["to"], json!(second));
	assert_eq!(named["results"]["added"], json!(["lime"]));
	Ok(())
}

/// What is wrong, the edit that makes it so, and the code and field of the refusal.
type Case = (&'static str, fn(&mut Value), Code, Option<&'static str>);

#[test]
fn recipes_refuse_what_they_do_not_know() {
	let stone = untextured(STONE);
	let cases: [Case; 20] = [
		(
			"a field of the recipe",
			|r| r["seed"] = json!(1),
			Code::InvalidRecipe,
			Some("seed"),
		),
		(
			"a later version",
			|r| r["version"] = json!(2),
			Code::UnsupportedVersion,
			Some("version"),
		),
		(
			"a field of a profile",
			|r| r["steps"][0]["profile"]["wearr"] = json!(1),
			Code::InvalidRecipe,
			Some("steps[0].profile.wearr"),
		),
		(
			"a number written as text",
			|r| r["steps"][0]["profile"]["wear"] = json!("big"),
			Code::InvalidRecipe,
			Some("steps[0].profile.wear"),
		),
		(
			"a count written as a fraction",
			|r| r["steps"][0]["profile"]["levels"][1]["segments"] = json!(14.5),
			Code::InvalidRecipe,
			Some("steps[0].profile.levels[1].segments"),
		),
		(
			"a curve",
			|r| r["steps"][0]["profile"]["curve"] = json!("spline"),
			Code::InvalidRecipe,
			Some("steps[0].profile.curve"),
		),
		(
			"an operation",
			|r| r["steps"][0]["op"] = json!("extrude"),
			Code::InvalidRecipe,
			Some("steps[0].op"),
		),
		(
			"a field of a material",
			|r| r["steps"][1]["roughness"] = json!([0.5]),
			Code::InvalidRecipe,
			Some("steps[1].roughness"),
		),
		(
			"a field of an output",
			|r| r["outputs"][0]["scale"] = json!(2),
			Code::InvalidRecipe,
			Some("outputs[0].scale"),
		),
		(
			"a level written as text",
			|r| node(r, 1)["level"] = json!("one"),
			Code::InvalidRecipe,
			Some("outputs[1].nodes[0].level"),
		),
		(
			"an output that names its surface beside its nodes",
			|r| r["outputs"][0]["mesh"] = json!("pebble"),
			Code::InvalidRecipe,
			Some("outputs[0].mesh"),
		),
		(
			"a second node in one file",
			|r| {
				let second = node(r, 0).clone();
				r["outputs"][0]["nodes"]
					.as_array_mut()
					.expect("nodes")
					.push(second);
			},
			Code::LimitExceeded,
			Some("outputs[0].nodes"),
		),
		(
			"a material that is not a step",
			|r| node(r, 0)["material"] = json!("gold"),
			Code::UnknownReference,
			Some("outputs[0].nodes[0].material"),
		),
		(
			"a level that the step lacks",
			|r| node(r, 1)["level"] = json!(2),
			Code::UnknownReference,
			Some("outputs[1].nodes[0].level"),
		),
		(
			"a level that nothing publishes",
			|r| {
				node(r, 1)["level"] = json!(0);
				r["outputs"][1]["checks"] = json!({});
			},
			Code::UnknownReference,
			Some("steps[0]"),
		),
		(
			"a file in another folder",
			|r| r["outputs"][0]["file"] = json!("../beach_stone.glb"),
			Code::InvalidRecipe,
			Some("outputs[0].file"),
		),
		(
			"two files that differ by case alone",
			|r| r["outputs"][1]["file"] = json!("Beach_Stone.glb"),
			Code::InvalidRecipe,
			Some("outputs[1].file"),
		),
		(
			"an exponent outside its range",
			|r| r["steps"][0]["profile"]["wear"] = json!(0),
			Code::LimitExceeded,
			Some("steps[0].profile.wear"),
		),
		(
			"an arc that is a full turn",
			|r| r["steps"][0]["arcDeg"] = json!({"start": 0, "sweep": 360}),
			Code::InvalidRecipe,
			Some("steps[0].arcDeg.sweep"),
		),
		(
			"more triangles than the budget",
			|r| r["steps"][0]["profile"]["levels"][0]["segments"] = json!(36),
			Code::CheckFailed,
			Some("outputs[0].checks.maxTriangles"),
		),
	];

	for (what, edit, code, field) in cases {
		let mut recipe = stone.clone();
		edit(&mut recipe);
		let failure = refused(&recipe);
		assert_eq!(failure.detail().code, code, "{what}: {failure}");
		assert_eq!(
			failure.detail().field.as_deref(),
			field,
			"{what}: {failure}"
		);
		assert!(!failure.detail().next.is_empty(), "{what}");
	}
}

#[test]
fn recipes_refuse_what_cannot_be_built_as_written() {
	let stone = untextured(STONE);
	// The budget is counted from the lattice, with the largest count that fits.
	let mut wide = stone.clone();
	wide["steps"][0]["profile"]["levels"][0]["segments"] = json!(36);
	let failure = refused(&wide);
	assert_eq!(failure.detail().measured, Some(json!(1584)));
	assert!(
		failure.detail().next.contains("to 35 or fewer"),
		"{failure}"
	);

	// A budget that no count of segments fits is said to be one, with the least that does.
	let mut starved = stone.clone();
	starved["outputs"][0]["checks"]["maxTriangles"] = json!(2);
	let next = refused(&starved).detail().next.clone();
	assert!(next.starts_with("no `segments` value fits"), "{next}");
	assert!(next.contains("raise the limit to 132 or more"), "{next}");

	let mut ramp = parsed(WALL);
	ramp["steps"][1]["source"]["height"] = json!(64);
	assert_eq!(
		refused(&ramp).detail().field.as_deref(),
		Some("steps[1].source.height")
	);
	let mut order = parsed(WALL);
	order["steps"].as_array_mut().expect("steps").swap(1, 2);
	assert_eq!(refused(&order).detail().code, Code::UnknownReference);

	// One key, two values: a reader that kept the last would build what nobody wrote.
	let twice = STONE.replace("\"wear\": 0.81,", "\"wear\": 0.81, \"wear\": 0.5,");
	assert_ne!(twice, STONE);
	let failure = Recipe::parse(&twice).expect_err("a key given twice");
	assert_eq!(failure.detail().code, Code::InvalidRecipe);
	assert_eq!(
		failure.detail().field.as_deref(),
		Some("steps[0].profile.wear")
	);
}

// Two rows that differ in the recipe and land on the same stored positions leave faces
// without area. The refusal names the row, not only the step.
#[test]
fn a_surface_that_collapses_names_its_row() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	recipe["steps"][0]["profile"]["levels"][0]["rows"][1] =
		json!({"radiusM": 1.980_000_000_000_1, "heightM": 1e-50, "v": 0.09});
	let failure = bench
		.run(&recipe)
		.expect_err("a row on top of the one before");
	let detail = failure.detail();
	assert_eq!(detail.code, Code::InvalidGeometry);
	assert_eq!(detail.step.as_deref(), Some("earth"));
	assert_eq!(
		detail.field.as_deref(),
		Some("steps[0].profile.levels[0].rows[1]")
	);
	assert!(Store::open(&bench.store())?.head()?.is_none());
	Ok(())
}

// Follows `next` the way an agent would: finds the field and the number, types them.
fn follow(recipe: &mut Value, next: &str) -> Result<()> {
	let mut quoted = next.split('`').skip(1).step_by(2);
	let field = quoted.next().context("a field")?;
	let step = quoted.next().context("a step")?;
	let steps = recipe["steps"].as_array_mut().context("steps")?;
	let profile = &mut steps
		.iter_mut()
		.find(|found| found["id"] == step)
		.with_context(|| format!("no step `{step}` for: {next}"))?["profile"];
	let after = |word: &str| -> Result<&str> {
		let rest = next.split_once(word).context("the word")?.1;
		rest.split_whitespace().next().context("a value")
	};

	if let Some(axis) = field.strip_prefix("profile.halfSizeM[") {
		let axis: usize = axis.trim_end_matches(']').parse()?;
		profile["halfSizeM"][axis] = json!(after(" to ")?.parse::<f64>()?);
		return Ok(());
	}

	ensure!(
		field == "radiusM" || field == "heightM",
		"unknown advice: {next}"
	);
	let level: usize = after("in level ")?.parse()?;
	let factor: f64 = after(" by ")?.parse()?;
	let decimals: usize = after("product to ")?.parse()?;

	for row in profile["levels"][level]["rows"]
		.as_array_mut()
		.context("rows")?
	{
		let product = row[field].as_f64().context("a number")? * factor;
		row[field] = json!(format!("{product:.decimals$}").parse::<f64>()?);
	}

	Ok(())
}

// Runs a recipe and follows its advice until it publishes. Returns every piece of
// advice that was given on the way.
fn advised(recipe: &mut Value) -> Result<Vec<String>> {
	let bench = Bench::new()?;
	let mut given = Vec::new();

	for _ in 0..6 {
		let Err(failure) = bench.run(recipe) else {
			return Ok(given);
		};
		let next = failure.detail().next.clone();
		ensure!(!given.contains(&next), "the advice repeats: {next}");
		follow(recipe, &next)?;
		given.push(next);
	}

	anyhow::bail!("six edits did not reach the target: {given:?}")
}

// Advice is tried on the real builder before it is given, so following it publishes,
// however tight the tolerance and however the size depends on the field.
#[test]
fn advice_reaches_the_target() -> Result<()> {
	// A tolerance finer than four decimals of a metre can express.
	let mut tight = untextured(STONE);
	tight["steps"][0]["profile"]["halfSizeM"] = json!([0.0437, 0.0163, 0.0331]);
	tight["outputs"][0]["checks"]["sizeMm"] =
		json!({"target": [82.2, 30.9, 61.1], "tolerance": 0.05});
	tight["outputs"][1]["checks"] = json!({});
	let given = advised(&mut tight)?;
	assert_eq!(given.len(), 3, "one edit an axis: {given:?}");
	assert!(given[0].starts_with("set `profile.halfSizeM["), "{given:?}");

	// A height that does not grow in proportion to the field that sets it: most of it
	// is the twist, so a third of the half size takes off a quarter of the height.
	for twist in [0.02, 0.03] {
		let mut twisted = untextured(STONE);
		twisted["steps"][0]["profile"]["twistM"] = json!(twist);
		let given = advised(&mut twisted)?;
		assert_eq!(given.len(), 1, "one edit lands at {twist}: {given:?}");
	}

	// Rows, scaled by a factor and written to the decimals the advice names.
	let mut wall = untextured(WALL);
	wall["outputs"][0]["checks"]["sizeMm"] =
		json!({"target": [2500, 3000, 5000], "tolerance": 0.05});
	wall["outputs"][1]["checks"] = json!({});
	let given = advised(&mut wall)?;
	assert_eq!(given.len(), 2, "{given:?}");
	Ok(())
}

// One radius cannot make a half ring 2500 mm deep and 3960 mm wide. Advice that
// fixed one and then the other would go on for ever.
#[test]
fn advice_says_when_no_value_exists() {
	let bench = Bench::new().expect("a scratch folder");
	let mut wall = untextured(WALL);

	for output in 0..2 {
		wall["outputs"][output]["checks"]["sizeMm"]["target"] = json!([2500, 2750, 3960]);
	}

	let failure = bench.run(&wall).expect_err("a target that no radius meets");
	let next = &failure.detail().next;
	assert!(
		next.starts_with("no value of a factor on `radiusM` satisfies `checks.sizeMm`"),
		"{next}"
	);
	assert!(next.contains("x needs 1.263 and z needs 1"), "{next}");

	// A twist taller than the target, which no height can take back.
	let mut twisted = untextured(STONE);
	twisted["steps"][0]["profile"]["twistM"] = json!(0.05);
	let failure = bench.run(&twisted).expect_err("a twist above the target");
	let next = &failure.detail().next;
	assert!(
		next.starts_with("no value of `profile.halfSizeM[1]` satisfies"),
		"{next}"
	);
}

// The check that missed by the most leads, whatever the order of the outputs.
#[test]
fn failed_checks_are_listed_largest_first() {
	let bench = Bench::new().expect("a scratch folder");
	let mut recipe = untextured(WALL);
	let stretch = |recipe: &mut Value, level: usize, factor: f64| {
		let rows = recipe["steps"][0]["profile"]["levels"][level]["rows"]
			.as_array_mut()
			.expect("rows");

		for row in rows {
			row["heightM"] = json!(row["heightM"].as_f64().expect("a height") * factor);
		}
	};
	stretch(&mut recipe, 0, 1.1);
	stretch(&mut recipe, 1, 1.5);
	let failure = bench.run(&recipe).expect_err("both levels too tall");
	let detail = failure.detail();
	assert_eq!(detail.field.as_deref(), Some("outputs[1].checks.sizeMm"));
	assert_eq!(detail.related.len(), 1);
	assert_eq!(
		detail.related[0].field.as_deref(),
		Some("outputs[0].checks.sizeMm")
	);
}

#[test]
fn inputs_are_read_only_under_their_lock() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let recipe = bench.recipe(&parsed(STONE))?;
	let lock_path = bench.root.path().join("inputs.lock.json");
	Project::load(&recipe)?;

	let pigment = bench.root.path().join(PIGMENT_FILES[0]);
	let mut pixels = fs::read(&pigment)?;
	pixels[0] ^= 1;
	fs::write(&pigment, &pixels)?;
	let failure = evaluate::check(&recipe, Choice::Direct).expect_err("a changed input");
	assert_eq!(failure.detail().code, Code::InvalidInput);
	assert_eq!(
		failure.detail().field.as_deref(),
		Some("inputs.pigmentColour.sha256")
	);
	assert_eq!(failure.detail().measured, Some(json!(sha256(&pixels))));
	pixels[0] ^= 1;
	fs::write(&pigment, &pixels)?;

	let mut lock = parsed(STONE_LOCK);
	lock["inputs"]["pigmentColour"]["file"] = json!("../recipe.json");
	fs::write(&lock_path, lock.to_string())?;
	let failure = evaluate::check(&recipe, Choice::Direct).expect_err("a path out of the folder");
	assert!(
		failure
			.detail()
			.message
			.contains("leaves the recipe's folder"),
		"{failure}"
	);

	let mut lock = parsed(STONE_LOCK);
	lock["inputs"]["pigmentColour"]["width"] = json!("wide");
	fs::write(&lock_path, lock.to_string())?;
	let failure = evaluate::check(&recipe, Choice::Direct).expect_err("a width that is no number");
	assert_eq!(
		failure.detail().field.as_deref(),
		Some("inputs.pigmentColour.width")
	);

	let mut unlisted = parsed(STONE);
	unlisted["steps"][1]["source"]["name"] = json!("moss");
	fs::write(&lock_path, STONE_LOCK)?;
	let failure = evaluate::check(&bench.recipe(&unlisted)?, Choice::Direct)
		.expect_err("an input not locked");
	assert_eq!(failure.detail().code, Code::UnknownReference);
	assert_eq!(failure.detail().step.as_deref(), Some("colour"));
	assert_eq!(
		failure.detail().field.as_deref(),
		Some("steps[1].source.name")
	);
	assert_eq!(
		failure.detail().allowed,
		Some(json!(["pigmentColour", "pigmentNormal"]))
	);
	Ok(())
}

// A link is followed to what it names, and what it names must still be the recipe's.
#[cfg(unix)]
#[test]
fn a_link_out_of_the_folder_is_not_read() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let recipe = bench.recipe(&parsed(STONE))?;
	let pigment = bench.root.path().join(PIGMENT_FILES[0]);
	let elsewhere = tempfile::tempdir()?;
	let outside = elsewhere.path().join("pixels");
	fs::rename(&pigment, &outside)?;
	std::os::unix::fs::symlink(&outside, &pigment)?;
	let failure = Project::load(&recipe).err().context("a link that leaves")?;
	assert_eq!(failure.detail().code, Code::InvalidInput);
	assert!(
		failure
			.detail()
			.message
			.contains("is a link that leaves the recipe's folder"),
		"{failure}"
	);

	// The same pixels behind a link that stays inside are the recipe's own.
	fs::remove_file(&pigment)?;
	let inside = bench.root.path().join("kept");
	fs::rename(&outside, &inside)?;
	std::os::unix::fs::symlink(&inside, &pigment)?;
	Project::load(&recipe)?;
	Ok(())
}

// What an encoder is called when it must not be reached: starting it fails.
fn no_program() -> Encoder {
	Encoder {
		codec: Codec {
			encoder: "an encoder".into(),
			identity: "one build of it".into(),
		},
		program: Some(PathBuf::new()),
	}
}

fn textures(store: &Path) -> Result<Vec<String>> {
	let mut cached = names(&store.join("cache"))?;
	cached.retain(|name| name.starts_with("image-"));
	Ok(cached.into_iter().collect())
}

// Those of them that are published as they are, each beside the entry that proves it.
fn texture_files(store: &Path) -> Result<Vec<String>> {
	let mut cached = textures(store)?;
	cached.retain(|name| Path::new(name).extension().is_some());
	Ok(cached)
}

// An input can change after the run has proved it and before a step encodes it. What
// then reaches the encoder would be cached and published under the name of the bytes
// that the lock lists. The bytes that are encoded are the ones that are proved.
#[test]
fn an_input_that_changes_once_proved_is_not_encoded() -> Result<()> {
	type Change = fn(&mut Vec<u8>);
	let changes: [(&str, Change, Option<&str>); 6] = [
		(
			"other pixels",
			|pixels| pixels[7] ^= 1,
			Some("inputs.pigmentColour.sha256"),
		),
		(
			"one byte short",
			|pixels| pixels.truncate(pixels.len() - 1),
			Some("inputs.pigmentColour"),
		),
		(
			"one pixel short",
			|pixels| pixels.truncate(pixels.len() - 3),
			Some("inputs.pigmentColour"),
		),
		(
			"half of it",
			|pixels| pixels.truncate(pixels.len() / 2),
			Some("inputs.pigmentColour"),
		),
		("nothing", Vec::clear, Some("inputs.pigmentColour")),
		(
			"one byte more",
			|pixels| pixels.push(0),
			Some("inputs.pigmentColour"),
		),
	];
	let bench = Bench::new()?.with_pigment()?;
	let recipe = bench.recipe(&parsed(STONE))?;
	let pigment = bench.root.path().join(PIGMENT_FILES[0]);
	let proved = fs::read(&pigment)?;

	for (change, edit, field) in changes {
		let store = Store::create(&bench.root.path().join(change))?;
		let project = Project::load(&recipe)?;
		let mut pixels = proved.clone();
		edit(&mut pixels);
		fs::write(&pigment, &pixels)?;
		let failure = project
			.evaluate(Some(&no_program()), pins::CURRENT, &store.lock()?, None)
			.expect_err("an input that changed");
		assert_eq!(
			failure.detail().code,
			Code::InvalidInput,
			"{change}: {failure}"
		);
		assert_eq!(failure.detail().field.as_deref(), field, "{change}");
		assert_eq!(textures(store.root())?, Vec::<String>::new(), "{change}");
		assert!(
			store.head()?.is_none() && store.known()?.is_empty(),
			"{change}"
		);

		// With the file as the lock has it, the same store gets as far as the encoder.
		fs::write(&pigment, &proved)?;
		let failure = Project::load(&recipe)?
			.evaluate(Some(&no_program()), pins::CURRENT, &store.lock()?, None)
			.expect_err("no encoder");
		assert_eq!(
			failure.detail().code,
			Code::CodecFailed,
			"{change}: {failure}"
		);
	}

	// A file that is gone is an error of its own.
	let project = Project::load(&recipe)?;
	fs::remove_file(&pigment)?;
	let store = Store::create(&bench.root.path().join("gone"))?;
	let failure = project
		.evaluate(Some(&no_program()), pins::CURRENT, &store.lock()?, None)
		.expect_err("an input that is gone");
	assert_eq!(failure.detail().code, Code::Io);
	Ok(())
}

// The same with a real encoder, which would take the wrong pixels without a word.
#[test]
fn a_run_after_a_changed_input_publishes_what_the_lock_names() -> Result<()> {
	let quiet = Bench::new()?.with_pigment()?;
	let reply = quiet.run(&parsed(STONE))?;
	let digests = |folder: &Path| -> Result<Vec<String>> {
		let mut found = files(folder)?;
		found.retain(|path, _| !path.ends_with("revision.json"));
		Ok(found.into_values().collect())
	};
	let right = digests(&quiet.revision(&reply)?)?;

	let bench = Bench::new()?.with_pigment()?;
	let recipe = bench.recipe(&parsed(STONE))?;
	let pigment = bench.root.path().join(PIGMENT_FILES[0]);
	let proved = fs::read(&pigment)?;
	let store = Store::create(&bench.store())?;
	let project = Project::load(&recipe)?;
	let encoder = project.encoder(Choice::Direct)?;
	fs::write(&pigment, vec![200; proved.len()])?;
	let changed = project.evaluate(encoder.as_ref(), pins::CURRENT, &store.lock()?, None);
	let cached = textures(&bench.store())?;
	fs::write(&pigment, &proved)?;
	let again = bench.run(&parsed(STONE))?;
	assert_eq!(again["revision"], reply["revision"]);
	assert!(
		digests(&bench.revision(&again)?)? == right,
		"the name of the locked pixels serves others"
	);
	let failure = changed.expect_err("an input that changed");
	assert_eq!(failure.detail().code, Code::InvalidInput, "{failure}");
	assert_eq!(cached, Vec::<String>::new());
	Ok(())
}

// The digest of an input is remembered as that of an encoder is, and no longer than the
// file stands still. What a step encodes is proved by its bytes all the same.
#[cfg(unix)]
#[test]
fn a_remembered_input_is_digested_again_when_it_changes() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let recipe = bench.recipe(&parsed(STONE))?;
	let later = SystemTime::now() + Duration::from_mins(1);
	let recalled = |project: &Project| -> Result<Vec<Remembered>> {
		Ok(serde_json::from_value(json!(project.remembered()))?)
	};

	// Files this new could be written again within the same tick of their clock.
	assert_eq!(recalled(&Project::load(&recipe)?)?, []);
	let noted = recalled(&Project::recall(&recipe, &[], later)?)?;
	assert_eq!(noted.len(), PIGMENT_FILES.len());

	// The first input under a digest that no file has. The lock names it, and only the
	// note says that the file holds it: while the file stands, the note is believed.
	let planted = sha256(b"planted");
	let lock = bench.root.path().join("inputs.lock.json");
	let real = noted[0].identity.clone();
	fs::write(&lock, STONE_LOCK.replace(&real, &planted))?;
	assert!(Project::recall(&recipe, &noted, later).is_err());
	let mut marked = noted.clone();
	marked[0].identity = planted;
	let project = Project::recall(&recipe, &marked, later)?;
	assert_eq!(recalled(&project)?, marked);

	// Its pixels are not encoded on the word of a note.
	let store = Store::create(&bench.store())?;
	let encoder = project.encoder(Choice::Direct)?;
	let failure = project
		.evaluate(encoder.as_ref(), pins::CURRENT, &store.lock()?, None)
		.expect_err("pixels that the lock does not name");
	assert_eq!(failure.detail().code, Code::InvalidInput, "{failure}");
	assert_eq!(textures(&bench.store())?, Vec::<String>::new());

	// A rewrite of the same length that puts the old time back is a rewrite.
	fs::write(&lock, STONE_LOCK)?;
	let pigment = bench.root.path().join(PIGMENT_FILES[0]);
	let modified = fs::metadata(&pigment)?.modified()?;
	let mut pixels = fs::read(&pigment)?;
	pixels[7] ^= 1;
	std::thread::sleep(Duration::from_millis(20));
	fs::write(&pigment, &pixels)?;
	fs::File::options()
		.write(true)
		.open(&pigment)?
		.set_modified(modified)?;
	let failure = Project::recall(&recipe, &noted, later)
		.err()
		.context("an input that changed")?;
	assert_eq!(failure.detail().measured, Some(json!(sha256(&pixels))));
	Ok(())
}

// A run leaves its notes in the store, and the next one takes them from there.
#[cfg(unix)]
#[test]
fn a_store_keeps_what_was_seen_of_the_inputs() -> Result<()> {
	use std::os::unix::fs::MetadataExt;
	let bench = Bench::new()?.with_pigment()?;
	let mut recipe = parsed(STONE);
	let note = bench.store().join("inputs.json");
	bench.run(&recipe)?;
	assert!(!note.exists(), "the inputs are too new to be known again");

	// Until then every run takes the digests, and the first after that notes them.
	std::thread::sleep(Duration::from_millis(2100));
	bench.run(&recipe)?;
	let noted: Vec<Remembered> = serde_json::from_slice(&fs::read(&note)?)?;
	assert_eq!(noted.len(), PIGMENT_FILES.len());

	// Nothing new to note, and a recipe that reads no input takes nothing away.
	let written = fs::metadata(&note)?.ino();
	recipe["steps"][4]["roughness"] = json!(0.5);
	bench.run(&recipe)?;
	bench.run(&untextured(WALL))?;
	assert_eq!(fs::metadata(&note)?.ino(), written);
	Ok(())
}

// What a path names is settled before it is read: a pipe would never end, and a file
// of another length is not the image it is declared to be, however large it is.
#[cfg(unix)]
#[test]
fn inputs_are_sized_before_they_are_read() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let recipe = bench.recipe(&parsed(STONE))?;
	let pigment = bench.root.path().join(PIGMENT_FILES[0]);
	let lock_path = bench.root.path().join("inputs.lock.json");

	// Three gibibytes that take no room on disk, and would take all of it in memory.
	let huge = 3 << 30;
	fs::File::options()
		.write(true)
		.open(&pigment)?
		.set_len(huge)?;
	let failure = evaluate::check(&recipe, Choice::Direct).expect_err("a file of another length");
	let detail = failure.detail();
	assert_eq!(detail.code, Code::InvalidInput);
	assert_eq!(detail.field.as_deref(), Some("inputs.pigmentColour"));
	assert_eq!(detail.measured, Some(json!(huge)));
	assert_eq!(detail.allowed, Some(json!(512 * 256 * 3)));

	fs::remove_file(&pigment)?;
	let made = std::process::Command::new("mkfifo")
		.arg(&pigment)
		.status()?;
	ensure!(made.success(), "mkfifo is needed for this test");
	let failure = evaluate::check(&recipe, Choice::Direct).expect_err("a pipe");
	assert_eq!(failure.detail().code, Code::InvalidInput);
	assert_eq!(
		failure.detail().field.as_deref(),
		Some("inputs.pigmentColour")
	);
	assert!(
		failure.detail().message.contains("not a regular file"),
		"{failure}"
	);

	// A size whose byte count does not fit a machine word is refused as a size.
	let mut lock = parsed(STONE_LOCK);
	lock["inputs"]["pigmentColour"]["width"] = json!(1_u64 << 40);
	lock["inputs"]["pigmentColour"]["height"] = json!(1_u64 << 40);
	fs::write(&lock_path, lock.to_string())?;
	let failure = evaluate::check(&recipe, Choice::Direct).expect_err("a size beyond any texture");
	let detail = failure.detail();
	assert_eq!(detail.measured, Some(json!([1_u64 << 40, 1_u64 << 40])));
	assert_eq!(detail.allowed, Some(json!([1, 4096])));

	let failure =
		evaluate::check(bench.root.path(), Choice::Direct).expect_err("a folder as the recipe");
	assert_eq!(failure.detail().code, Code::InvalidInput);
	let long = bench.root.path().join("long.json");
	fs::File::create(&long)?.set_len(5 << 20)?;
	let failure = evaluate::check(&long, Choice::Direct).expect_err("a recipe beyond the limit");
	assert_eq!(failure.detail().code, Code::LimitExceeded);
	assert_eq!(failure.detail().measured, Some(json!(5 << 20)));
	Ok(())
}

// Every level may be within its limits while the recipe as a whole is hours of work.
// The sum is counted and refused before a point is placed, and `check` shows it.
#[test]
fn work_is_counted_and_bounded_before_it_starts() -> Result<()> {
	let bench = Bench::new()?;
	let estimate = evaluate::check(&bench.recipe(&untextured(STONE))?, Choice::Direct)?;
	let tests = estimate["work"]["visibilityTests"]
		.as_u64()
		.context("a count")?;
	assert_eq!(tests, (750 * 32 * 187) + (100 * 32 * 25));
	assert_eq!(estimate["work"]["allowed"], MAX_RAY_TESTS);
	assert!(estimate["work"]["estimatedSeconds"].as_f64() < Some(1.));

	// Eight levels, each a few triangles below the limit of one.
	let mut heavy = untextured(STONE);
	let level = json!({"segments": 104, "sections": 106});
	heavy["steps"][0]["profile"]["levels"] = json!(vec![level; 8]);
	let mut outputs = Vec::new();

	for level in 0..8 {
		outputs.push(json!({
			"file": format!("level{level}.glb"),
			"nodes": [{"name": "solid", "mesh": "pebble", "level": level, "material": "skin"}],
		}));
	}

	heavy["outputs"] = json!(outputs);
	let started = std::time::Instant::now();
	let failure = bench
		.run(&heavy)
		.expect_err("more work than one evaluation may ask");
	assert!(started.elapsed() < Duration::from_secs(5), "refused late");
	let detail = failure.detail();
	assert_eq!(detail.code, Code::LimitExceeded);
	assert_eq!(detail.field.as_deref(), Some("steps[0].profile.levels[0]"));
	assert_eq!(detail.allowed, Some(json!([0, MAX_RAY_TESTS])));
	assert!(detail.measured.as_ref().and_then(Value::as_u64) > Some(MAX_RAY_TESTS));
	assert!(
		detail
			.next
			.starts_with("no `segments` value of level 0 in step `pebble` fits"),
		"{failure}"
	);
	let refused =
		evaluate::check(&bench.recipe(&heavy)?, Choice::Direct).expect_err("the estimate as well");
	assert_eq!(refused.detail().code, Code::LimitExceeded);

	// One level too heavy beside two that fit: the advice is a count, and it holds.
	heavy["steps"][0]["profile"]["levels"] = json!([
		{"segments": 104, "sections": 106}, {"segments": 104, "sections": 106},
		{"segments": 60, "sections": 60}
	]);
	heavy["outputs"]
		.as_array_mut()
		.context("outputs")?
		.truncate(3);
	let failure =
		evaluate::check(&bench.recipe(&heavy)?, Choice::Direct).expect_err("three heavy levels");
	let next = &failure.detail().next;
	let fit: u64 = next
		.strip_prefix("set `segments` of level 0 in step `pebble` to ")
		.and_then(|rest| rest.split_whitespace().next())
		.with_context(|| format!("a count in: {next}"))?
		.parse()?;
	heavy["steps"][0]["profile"]["levels"][0]["segments"] = json!(fit + 1);
	assert!(
		evaluate::check(&bench.recipe(&heavy)?, Choice::Direct).is_err(),
		"one more is too many"
	);
	heavy["steps"][0]["profile"]["levels"][0]["segments"] = json!(fit);
	let estimate = evaluate::check(&bench.recipe(&heavy)?, Choice::Direct)?;
	assert!(estimate["work"]["visibilityTests"].as_u64() <= Some(MAX_RAY_TESTS));
	Ok(())
}

#[test]
fn store_drops_what_was_used_longest_ago() -> Result<()> {
	let root = tempfile::tempdir()?;
	let mut store = Store::create(root.path())?;
	store.cache_bytes = 350;
	let writer = store.lock()?;
	let day = Duration::from_hours(24);
	let [oldest, middle, newest] = ["oldest", "middle", "newest"].map(|key| sha256(key.as_bytes()));

	for (age, key) in [(3, &oldest), (2, &middle), (1, &newest)] {
		writer.cache("mesh", key, &[0; 100])?;
		let path = root.path().join("cache").join(format!("mesh-{key}"));
		let used = SystemTime::now() - day * age;
		fs::File::options()
			.write(true)
			.open(path)?
			.set_modified(used)?;
	}

	// Reading is use, so the oldest entry becomes the newest.
	assert!(writer.cached("mesh", &oldest)?.is_some());
	writer.sweep()?;
	assert!(writer.cached("mesh", &middle)?.is_none());
	assert_eq!(writer.cached("mesh", &oldest)?, Some(vec![0; 100]));
	assert!(writer.cached("mesh", &newest)?.is_some());
	Ok(())
}

// Revisions beyond the count go, oldest first, except the two that `head` names:
// the current one and the one that `changes` compares it with.
#[test]
fn old_revisions_go_and_the_two_that_head_names_stay() -> Result<()> {
	let root = tempfile::tempdir()?;
	let store = Store::create(root.path())?;
	let writer = store.lock()?;
	let name = |n: usize| format!("{n:016x}");
	let age = |n: usize, days: u32| -> Result<()> {
		let record = store.folder(&name(n)).join("revision.json");
		let used = SystemTime::now() - Duration::from_hours(24) * days;
		fs::File::options()
			.write(true)
			.open(record)?
			.set_modified(used)?;
		Ok(())
	};
	let publish = |n: usize| writer.publish(writer.stage()?, &name(n), &bare_record(&name(n)));

	for n in 0..REVISIONS_KEPT {
		publish(n)?;
	}

	writer.advance(&name(0))?;
	writer.advance(&name(1))?;

	// The two that `head` names are the oldest of all, as in a store that was copied.
	for n in 0..REVISIONS_KEPT {
		age(n, 100 - n as u32)?;
	}

	// Somebody keeps notes beside the models of an old one.
	let notes = store.folder(&name(3)).join("write-up.md");
	fs::write(&notes, "mine")?;
	writer.sweep()?;
	assert_eq!(
		store.known()?.len(),
		REVISIONS_KEPT,
		"nothing to make room for"
	);

	// Each newcomer takes the place of the oldest that may go: neither of the two that
	// `head` names, nor the one with the notes.
	for (newcomer, gone) in [(100, 2), (101, 4), (102, 5)] {
		assert!(store.known()?.contains(&name(gone)));
		publish(newcomer)?;
		let known = store.known()?;
		assert!(!known.contains(&name(gone)), "{known:?}");
		assert!(known.contains(&name(newcomer)), "{known:?}");
		assert_eq!(known.len(), REVISIONS_KEPT);
	}

	let known = store.known()?;
	assert!(known.contains(&name(1)), "the current revision");
	assert!(known.contains(&name(0)), "the one it replaced");
	assert_eq!(fs::read(notes)?, b"mine");
	Ok(())
}

// Moves away what one failure after another says to, until the run goes through. Returns
// what was moved, in order, each from where it was to where it is now.
fn follow_to_the_end(
	bench: &Bench,
	recipe: &Value,
	mut failure: Failure,
) -> Result<Vec<(PathBuf, PathBuf)>> {
	let mut moved = Vec::new();

	loop {
		let next = &failure.detail().next;
		let named = next
			.strip_prefix("move ")
			.and_then(|rest| rest.split_once(" out of the store"));
		let from = PathBuf::from(named.with_context(|| format!("no move in `{next}`"))?.0);
		let to = bench.root.path().join(format!("moved-{}", moved.len()));
		fs::rename(&from, &to)?;
		moved.push((from, to));
		ensure!(moved.len() < 10, "the advice leads nowhere: {moved:?}");

		match bench.run(recipe) {
			Ok(_) => return Ok(moved),
			Err(next) => failure = next,
		}
	}
}

// A result changed after it was cached is damage, whether it still reads as a mesh or
// not, and is reported instead of being built into a revision.
#[test]
fn damaged_cache_entry_is_reported_and_never_published() -> Result<()> {
	for damage in [
		// One coordinate of one vertex: a valid mesh of another shape.
		(|bytes: &mut Vec<u8>| {
			bytes[MESH_IN_ENTRY..MESH_IN_ENTRY + 4].copy_from_slice(&2.5_f32.to_le_bytes());
		}) as fn(&mut Vec<u8>),
		|bytes: &mut Vec<u8>| bytes.truncate(MESH_IN_ENTRY),
		|bytes: &mut Vec<u8>| bytes.truncate(4),
	] {
		let bench = Bench::new()?;
		let mut recipe = untextured(WALL);

		// Without checks, so that nothing but the digest stands in the way.
		for output in 0..2 {
			recipe["outputs"][output]["checks"] = json!({});
		}

		bench.run(&recipe)?;
		let before = published(&bench.store())?;

		for path in files(&bench.store().join("cache"))?.into_keys() {
			let mut bytes = fs::read(&path)?;
			damage(&mut bytes);
			fs::write(path, bytes)?;
		}

		recipe["steps"][1]["roughness"] = json!(0.5);
		let failure = bench.run(&recipe).expect_err("a damaged cache entry");
		assert_eq!(failure.detail().code, Code::InvalidStore);
		assert_eq!(published(&bench.store())?, before);
		follow_to_the_end(&bench, &recipe, failure)?;
	}

	Ok(())
}

// Every texture is one file, in the cache and in each revision that publishes it. Nobody
// may write to it, because a change in one place would be a change in all.
#[cfg(unix)]
#[test]
fn revisions_share_the_files_of_their_textures() -> Result<()> {
	use std::os::unix::fs::MetadataExt;
	let bench = Bench::new()?.with_pigment()?;
	let mut recipe = parsed(STONE);
	let mut inodes = Vec::new();

	for roughness in [0.5, 0.6] {
		recipe["steps"][4]["roughness"] = json!(roughness);
		let reply = bench.run(&recipe)?;
		let folder = bench.revision(&reply)?;
		let record: Value = serde_json::from_slice(&fs::read(folder.join("revision.json"))?)?;
		let mut found = BTreeSet::new();

		for texture in record["textures"].as_array().context("textures")? {
			let path = folder.join(texture["file"].as_str().context("a file")?);
			let data = fs::metadata(&path)?;
			assert_eq!(json!(sha256(&fs::read(&path)?)), texture["sha256"]);
			assert_eq!(json!(data.len()), texture["bytes"]);
			assert_eq!(data.mode() & 0o777, 0o444, "{}", path.display());
			found.insert(data.ino());
		}

		inodes.push(found);
	}

	let cache = bench.store().join("cache");
	let cached: BTreeSet<_> = texture_files(&bench.store())?
		.iter()
		.map(|name| Ok(fs::metadata(cache.join(name))?.ino()))
		.collect::<Result<_>>()?;
	assert_eq!(cached.len(), 3);
	assert_eq!(inodes, [cached.clone(), cached]);
	Ok(())
}

// A cached file is held to the digest that it was stored with each time a revision takes
// it. Whatever else stands in its place is reported, and a run rebuilds it once it is gone.
#[test]
fn a_damaged_texture_is_reported_and_never_published() -> Result<()> {
	type Damage = fn(&Path) -> Result<()>;
	let damages: &[(&str, Damage)] = &[
		("other bytes", |file| {
			let mut bytes = fs::read(file)?;
			*bytes.last_mut().context("a texture")? ^= 1;
			fs::remove_file(file)?;
			Ok(fs::write(file, bytes)?)
		}),
		("nothing in it", |file| {
			fs::remove_file(file)?;
			Ok(fs::write(file, "")?)
		}),
		("a folder", |file| {
			fs::remove_file(file)?;
			Ok(fs::create_dir(file)?)
		}),
		#[cfg(unix)]
		("a link to the same bytes", |file| {
			let aside = file.with_extension("aside");
			fs::rename(file, &aside)?;
			Ok(std::os::unix::fs::symlink(aside, file)?)
		}),
	];

	for &(what, damage) in damages {
		let bench = Bench::new()?.with_pigment()?;
		let mut recipe = parsed(STONE);
		bench.run(&recipe)?;
		let before = published(&bench.store())?;
		let cached = texture_files(&bench.store())?;
		let file = bench.store().join("cache").join(&cached[0]);
		damage(&file)?;
		recipe["steps"][4]["roughness"] = json!(0.5);
		let failure = bench.run(&recipe).expect_err(what);
		assert_eq!(failure.detail().code, Code::InvalidStore, "{what}");
		assert_eq!(published(&bench.store())?, before, "{what}");
		let moved = follow_to_the_end(&bench, &recipe, failure)?;
		assert_eq!(moved.len(), 1, "{what}: {moved:?}");
		assert_eq!(moved[0].0, file, "{what}");
		let after = files(&bench.revision(&bench.ask(&Query::Summary)?)?)?;
		let textures = |files: &BTreeMap<PathBuf, String>| -> BTreeSet<String> {
			let files = files.iter();
			files
				.filter(|(path, _)| path.extension().is_some_and(|kind| kind == "ktx2"))
				.map(|(_, digest)| digest.clone())
				.collect()
		};
		assert_eq!(textures(&after), textures(&before), "{what}");
	}

	Ok(())
}

// A full cache lets a texture go with its entry. The revisions keep theirs, and what stands
// in the place of a cached file without an entry to prove it is somebody else's.
#[test]
fn a_full_cache_gives_up_textures_that_are_published() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let recipe = parsed(STONE);
	let reply = bench.run(&recipe)?;
	let before = published(&bench.store())?;
	let cache = bench.store().join("cache");
	let cached = textures(&bench.store())?;
	assert_eq!(cached.len(), 6, "three entries and three files");
	let changed = cache.join(&cached[1]);
	fs::remove_file(&changed)?;
	fs::write(&changed, "mine")?;
	let mut full = Store::open(&bench.store())?;
	full.cache_bytes = 0;
	full.lock()?.sweep()?;
	assert_eq!(names(&cache)?, cached[..2].iter().cloned().collect());
	assert_eq!(published(&bench.store())?, before);

	// Without its entry too, and still no run writes over it.
	fs::remove_file(cache.join(&cached[0]))?;
	fs::remove_dir_all(bench.revision(&reply)?)?;
	let failure = bench.run(&recipe).expect_err("somebody else's file");
	assert_eq!(fs::read(&changed)?, b"mine");
	follow_to_the_end(&bench, &recipe, failure)?;
	assert_eq!(textures(&bench.store())?, cached);
	assert_eq!(published(&bench.store())?, before);
	Ok(())
}

// The name of a revision says what its files should hold. Before an evaluation answers
// "unchanged", it proves that they still do.
#[test]
fn a_published_file_that_changed_is_not_served() -> Result<()> {
	let bench = Bench::new()?;
	let recipe = untextured(WALL);
	let first = bench.run(&recipe)?;
	let folder = bench.revision(&first)?;
	let model = folder.join("house_wall_right.glb");
	let good = fs::read(&model)?;
	fs::write(&model, b"junk")?;
	let failure = bench
		.run(&recipe)
		.expect_err("junk under a revision's name");
	let detail = failure.detail();
	assert_eq!(detail.code, Code::InvalidStore);
	assert_eq!(detail.allowed, Some(json!(sha256(&good))));
	assert_eq!(detail.measured, Some(json!(sha256(b"junk"))));
	let cut = Query::Section {
		part: "house_wall_right.glb".into(),
		axis: 1,
		at_mm: 100.,
	};
	assert_eq!(
		bench
			.ask(&cut)
			.expect_err("a query of that file")
			.detail()
			.code,
		Code::InvalidStore
	);

	// The advice is to move the revision away, with what somebody keeps in it. After that
	// it is built again, the same.
	fs::write(folder.join("notes.md"), "mine")?;
	let moved = follow_to_the_end(&bench, &recipe, failure)?;
	assert_eq!(moved.len(), 1);
	assert_eq!(moved[0].0, folder);
	assert_eq!(fs::read(moved[0].1.join("notes.md"))?, b"mine");
	assert_eq!(fs::read(moved[0].1.join("house_wall_right.glb"))?, b"junk");
	fs::remove_dir_all(&folder)?;
	let again = bench.run(&recipe)?;
	assert_eq!(again["revision"], first["revision"]);
	assert_eq!(again["reused"], json!(["earth[0]", "earth[1]"]));
	assert_eq!(fs::read(&model)?, good);
	Ok(())
}

// Advice about a damaged store never costs anybody a file: what it says to move is no more
// than what is damaged, and after that the same recipe goes through.
#[test]
fn advice_for_a_damaged_store_loses_nothing() -> Result<()> {
	for damaged in ["head.json", "last-run.json", "inputs.json", "revision.json"] {
		let bench = Bench::new()?;
		let recipe = untextured(WALL);
		let folder = bench.revision(&bench.run(&recipe)?)?;
		let theirs = theirs(&bench.store(), &["notes.md", "cache/notes.md"])?;
		fs::write(folder.join("notes.md"), "on this one")?;
		let (path, culprit) = if damaged == "revision.json" {
			(folder.join(damaged), folder.clone())
		} else {
			let path = bench.store().join(damaged);
			(path.clone(), path)
		};
		fs::write(&path, "junk")?;
		let failure = bench
			.ask(&Query::Status)
			.and_then(|_| bench.run(&recipe))
			.expect_err("a damaged file");
		assert_eq!(failure.detail().code, Code::InvalidStore, "{failure}");
		let moved = follow_to_the_end(&bench, &recipe, failure)?;
		let [(from, to)] = moved.as_slice() else {
			anyhow::bail!("{damaged} took {moved:?}");
		};
		assert_eq!(from, &culprit);
		let notes = if to.is_dir() { to } else { &folder };
		assert_eq!(fs::read(notes.join("notes.md"))?, b"on this one");
		let found = files(&bench.store())?;
		assert!(
			theirs
				.iter()
				.all(|(path, digest)| found.get(path) == Some(digest))
		);
		bench.ask(&Query::Status)?;
	}

	Ok(())
}

// A run can die at any instruction. Whatever it left is out of every reader's sight,
// is never taken for a revision, and is gone after the next run.
#[test]
fn what_an_interrupted_run_left_is_cleared() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	let first = bench.run(&recipe)?;
	recipe["steps"][1]["roughness"] = json!(0.5);
	let second = bench.run(&recipe)?;
	let store = bench.store();

	// Killed between staging and publishing, while writing a file, and while deleting.
	let staged = Store::open(&store)?.lock()?.stage()?.keep();
	fs::write(staged.join("half.glb"), b"half")?;
	let name = staged.file_name().and_then(|name| name.to_str());
	let died = name
		.and_then(|name| name.strip_prefix("stage-"))
		.context("a staged folder")?;
	fs::write(store.join(format!("write-{died}")), b"half")?;
	// A removal moves the whole revision out of sight before it deletes the first file, and
	// deletes the record last.
	let gone = Store::open(&store)?
		.lock()?
		.hide(&bench.revision(&first)?)?;
	let id = first["revision"].as_str().context("a revision")?;
	fs::remove_file(gone.join(id).join("house_wall_right.glb"))?;

	let summary = bench.ask(&Query::Summary)?;
	assert_eq!(summary["revision"], second["revision"]);
	let failure = bench
		.ask_about(first["revision"].as_str(), &Query::Summary)
		.expect_err("half a revision is no revision");
	assert_eq!(failure.detail().code, Code::UnknownRevision);
	assert_eq!(failure.detail().allowed, Some(json!([second["revision"]])));

	recipe["steps"][1]["roughness"] = json!(0.6);
	let third = bench.run(&recipe)?;
	assert_eq!(third["previous"], second["revision"]);
	assert_eq!(
		names(&store)?,
		[
			"cache",
			"head.json",
			"last-run.json",
			"lock",
			"revisions",
			"store.json"
		]
		.map(str::to_owned)
		.into()
	);
	let cached = names(&store.join("cache"))?;
	assert!(
		cached.iter().all(|name| name.starts_with("mesh-")),
		"{cached:?}"
	);
	Ok(())
}

// A folder is a store because an evaluation made it one. Any other folder with
// something in it is left as it is.
#[test]
fn a_folder_that_is_no_store_is_refused() -> Result<()> {
	let bench = Bench::new()?;
	fs::create_dir_all(bench.store())?;
	fs::write(bench.store().join("notes.txt"), "mine")?;
	let failure = bench
		.run(&untextured(WALL))
		.expect_err("a folder with other files");
	assert_eq!(failure.detail().code, Code::InvalidStore);
	assert!(failure.detail().next.contains("a new folder"), "{failure}");
	assert!(!failure.detail().next.contains("remove"), "{failure}");
	assert_eq!(names(&bench.store())?, ["notes.txt".to_owned()].into());

	// A folder of that name is no store either while it holds something.
	fs::remove_file(bench.store().join("notes.txt"))?;
	fs::create_dir_all(bench.store().join("cache"))?;
	fs::write(bench.store().join("cache").join("notes.txt"), "mine")?;
	let failure = bench
		.run(&untextured(WALL))
		.expect_err("a folder with a cache of its own");
	assert_eq!(failure.detail().code, Code::InvalidStore);
	assert_eq!(names(&bench.store())?, ["cache".to_owned()].into());
	assert_eq!(
		names(&bench.store().join("cache"))?,
		["notes.txt".to_owned()].into()
	);

	fs::remove_dir_all(bench.store().join("cache"))?;
	bench.run(&untextured(WALL))?;
	fs::write(bench.store().join("store.json"), r#"{"format": 1}"#)?;
	let failure = bench.ask(&Query::Summary).expect_err("another format");
	assert_eq!(failure.detail().code, Code::InvalidStore);
	assert!(
		failure.detail().message.contains("another version"),
		"{failure}"
	);
	assert!(failure.detail().next.contains("a new folder"), "{failure}");
	assert!(!failure.detail().next.contains("remove"), "{failure}");
	Ok(())
}

// The same words an agent types: run RECIPE --out FOLDER.
fn run_out(recipe: &Path, folder: &Path) -> std::result::Result<Value, Failure> {
	let args = ["run".as_ref(), recipe, "--out".as_ref(), folder]
		.map(|word: &Path| word.to_str().expect("a UTF-8 path").to_owned());
	cli::reply(&args, &[], &FIXED).expect("`run` is a recipe command")
}

// Writes each file, with its folders, and returns what `files` must find again.
fn theirs(store: &Path, paths: &[&str]) -> Result<BTreeMap<PathBuf, String>> {
	let mut written = BTreeMap::new();

	for path in paths {
		let path = store.join(path);
		let text = format!("{} is not the tool's", path.display());
		fs::create_dir_all(path.parent().context("a folder")?)?;
		fs::write(&path, &text)?;
		written.insert(path, sha256(text.as_bytes()));
	}

	Ok(written)
}

// A run removes only what a run wrote. Each of these names looks like one that the tool
// gives, or stands where the tool removes things, and none is the tool's.
#[test]
fn a_run_keeps_what_others_put_in_a_store() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	let store = bench.store();
	run_out(&bench.recipe(&recipe)?, &store)?;
	let theirs = theirs(
		&store,
		&[
			"write-up.md",
			// As long as the random end of a temporary name.
			"write-report",
			"stage-plans/write-up.md",
			"stage-plans/deep/notes.md",
			"stage-notes.md",
			"gone-fishing.md",
			"trash/keep.md",
			"cache/write-up.md",
			"cache/notes.md",
			"cache/mesh-notes.md",
			"revisions/notes.md",
			"revisions/drafts/plan.md",
			"revisions/0123456789abcdef/write-up.md",
			"revisions/fedcba9876543210",
		],
	)?;
	let lost = |when: &str| -> Result<()> {
		let found = files(&store)?;
		let lost: Vec<_> = theirs
			.iter()
			.filter(|(path, digest)| found.get(*path) != Some(digest))
			.map(|(path, _)| path.strip_prefix(&store).unwrap_or(path))
			.collect();
		ensure!(lost.is_empty(), "{when} took or changed {lost:?}");
		Ok(())
	};

	recipe["steps"][1]["roughness"] = json!(0.5);
	let edited = run_out(&bench.recipe(&recipe)?, &store)?;
	lost("an edit")?;
	assert_eq!(run_out(&bench.recipe(&recipe)?, &store)?["unchanged"], true);
	lost("the same recipe again")?;
	recipe["steps"][1]["roughness"] = json!(7);
	run_out(&bench.recipe(&recipe)?, &store).expect_err("a roughness of 7");
	lost("a failed edit")?;

	// Making room drops the tool's own results and nobody else's files.
	let mut full = Store::open(&store)?;
	full.cache_bytes = 0;
	full.lock()?.sweep()?;
	lost("an overfull cache")?;
	assert_eq!(
		names(&store.join("cache"))?,
		["mesh-notes.md", "notes.md", "write-up.md"]
			.map(str::to_owned)
			.into()
	);
	assert_eq!(
		full.known()?.len(),
		2,
		"a folder of another name is no revision"
	);
	assert_eq!(full.resolve(None)?, edited["revision"]);
	Ok(())
}

// A folder that holds anyone's file is refused before anything is written there, also
// when its name could be one of the tool's.
#[test]
fn a_run_makes_no_store_around_the_files_of_others() -> Result<()> {
	let folders: [&[&str]; 9] = [
		&["write-up.md"],
		&["write-report"],
		&["stage-plans/write-up.md"],
		&["stage-notes.md"],
		&["trash/keep.md"],
		&["cache/write-up.md"],
		&["lock"],
		&["lock", "write-up.md"],
		&["lock", "stage-plans/write-up.md"],
	];

	for paths in folders {
		let bench = Bench::new()?;
		let store = bench.store();
		let theirs = theirs(&store, paths)?;
		let reply = run_out(&bench.recipe(&untextured(WALL))?, &store);
		assert_eq!(files(&store)?, theirs, "a run into a folder of {paths:?}");
		let failure = reply.expect_err("a folder with other files");
		assert_eq!(failure.detail().code, Code::InvalidStore, "{paths:?}");

		// An empty lock says nothing about the file beside it.
		if paths.len() > 1 {
			fs::write(store.join("lock"), "")?;
			run_out(&bench.recipe(&untextured(WALL))?, &store)
				.expect_err("a folder with other files");
			assert_eq!(names(&store)?.len(), 2, "{paths:?}");
			assert_eq!(fs::read(store.join("lock"))?, b"", "{paths:?}");
		}
	}

	Ok(())
}

// The mark of a store goes into its lock. A link there leads to a file of somebody else, or
// makes one where there is none, so no writer opens it: not in a store, and not in a folder
// that is to be one.
#[cfg(unix)]
#[test]
fn nothing_is_written_through_a_link_in_place_of_the_lock() -> Result<()> {
	for made in [true, false] {
		for target in [Some(""), Some("mine"), None] {
			let case = format!("a store: {made}, the link leads to {target:?}");
			let bench = Bench::new()?;
			let recipe = untextured(WALL);
			let lock = bench.store().join("lock");
			let outside = bench.root.path().join("outside");
			fs::create_dir(&outside)?;

			if let Some(text) = target {
				fs::write(outside.join("file"), text)?;
			}

			if made {
				bench.run(&recipe)?;
				fs::remove_file(&lock)?;
			} else {
				fs::create_dir(bench.store())?;
			}

			std::os::unix::fs::symlink(outside.join("file"), &lock)?;
			let before = (files(&outside)?, names(&bench.store())?);
			let failure = bench.run(&recipe).expect_err(&case);
			assert_eq!(
				failure.detail().code,
				Code::InvalidStore,
				"{case}: {failure}"
			);
			assert_eq!((files(&outside)?, names(&bench.store())?), before, "{case}");

			if made {
				let store = Store::open(&bench.store())?;
				let failure = store.lock().err().context("a lock that is a link")?;
				let advice = format!("move {} away", lock.display());
				ensure!(failure.detail().next.contains(&advice), "{case}: {failure}");
				assert_eq!(files(&outside)?, before.0, "{case}");

				// The advice, followed.
				fs::remove_file(&lock)?;
				bench.run(&recipe)?;
				assert_eq!(files(&outside)?, before.0, "{case}");
			}
		}
	}

	Ok(())
}

// The first run makes the store, and can die at any instruction of that too. What it
// left is finished by the next run, whichever step it had reached.
#[test]
fn a_store_left_half_made_is_finished() -> Result<()> {
	const MARK: &str = "00112233445566778899aabbccddeeff";
	let marker = format!("write-{MARK}-dead");
	let steps: [&[&str]; 6] = [
		&[],
		// Before the mark was in the lock, and after.
		&["lock"],
		&["lock", MARK],
		&["lock", MARK, "revisions"],
		&["lock", MARK, "revisions", "cache"],
		&["lock", MARK, "revisions", "cache", &marker],
	];

	for reached in steps {
		let bench = Bench::new()?;
		fs::create_dir_all(bench.store())?;

		for name in reached {
			let path = bench.store().join(name);

			match *name {
				"revisions" | "cache" => fs::create_dir(path)?,
				MARK => fs::write(bench.store().join("lock"), MARK)?,
				_ => fs::write(path, b"")?,
			}
		}

		let recipe = bench.recipe(&untextured(WALL))?;
		let reply = run_out(&recipe, &bench.store()).map_err(|failure| {
			anyhow::anyhow!("a store that had reached {reached:?} is refused: {failure}")
		})?;
		assert_eq!(bench.ask(&Query::Summary)?["revision"], reply["revision"]);
		assert!(!bench.store().join(&marker).exists(), "{reached:?}");
	}

	Ok(())
}

// Writers that all find no store make one between them: each either makes it or
// finds it made, and none takes the makings of another for a stranger's files.
#[test]
fn first_writers_of_one_store_make_it_once() -> Result<()> {
	const WRITERS: usize = 8;

	for _ in 0..200 {
		let root = tempfile::tempdir()?;
		let folder = root.path().join("store");
		let start = std::sync::Barrier::new(WRITERS);
		let failures: Vec<String> = std::thread::scope(|scope| {
			let writers: Vec<_> = (0..WRITERS)
				.map(|_| {
					scope.spawn(|| {
						start.wait();
						Store::create(&folder).err()
					})
				})
				.collect();
			let joined = writers
				.into_iter()
				.filter_map(|writer| writer.join().expect("a writer"));
			joined.map(|failure| failure.to_string()).collect()
		});
		assert_eq!(failures, Vec::<String>::new());
		assert_eq!(
			names(&folder)?,
			["cache", "lock", "revisions", "store.json"]
				.map(str::to_owned)
				.into()
		);
	}

	Ok(())
}

// Three writers walk the same edits into one store. Each finds most revisions already
// published by another, every one of their runs succeeds, and no run leaves more
// revisions than a store keeps.
#[test]
fn writers_of_one_store_take_turns() -> Result<()> {
	const EDITS: usize = 24;
	let bench = Bench::new()?;
	let store = bench.store();
	let mut recipes = Vec::new();

	for edit in 0..EDITS {
		let mut recipe = untextured(WALL);
		recipe["steps"][1]["roughness"] = json!(edit as f64 / EDITS as f64);
		let path = bench.root.path().join(format!("edit-{edit}.json"));
		fs::write(&path, recipe.to_string())?;
		recipes.push(path);
	}

	let failures: Vec<_> = std::thread::scope(|scope| {
		let writers: Vec<_> = (0..3)
			.map(|_| {
				scope.spawn(|| {
					let mut wrong = Vec::new();

					for recipe in &recipes {
						let known = evaluate::run(recipe, &store, None, Choice::Direct)
							.and_then(|_| Store::open(&store)?.lock()?.known());

						match known {
							Ok(known) if known.len() <= REVISIONS_KEPT => {}
							Ok(known) => wrong.push(format!("{} revisions", known.len())),
							Err(failure) => wrong.push(failure.to_string()),
						}
					}

					wrong
				})
			})
			.collect();
		let joined = writers
			.into_iter()
			.map(|writer| writer.join().expect("a writer"));
		joined.flatten().collect()
	});
	assert_eq!(failures, Vec::<String>::new());
	let left = names(&store)?;
	assert!(
		left.iter().all(|name| !name.starts_with("stage-")),
		"{left:?}"
	);
	assert_eq!(Store::open(&store)?.known()?.len(), REVISIONS_KEPT);
	Ok(())
}

// One writer is enough to show what a store holds at rest. Room is made by the run that
// needs it, so a run that publishes nothing takes nothing away.
#[test]
fn a_store_never_holds_more_than_it_keeps() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	let mut made: Vec<String> = Vec::new();

	for edit in 1..=REVISIONS_KEPT + 4 {
		recipe["steps"][1]["roughness"] = json!(edit as f64 / 32.);
		let reply = bench.run(&recipe)?;
		made.push(reply["revision"].as_str().context("a revision")?.to_owned());
		let known: BTreeSet<_> = Store::open(&bench.store())?.known()?.into_iter().collect();
		let newest = made.iter().rev().take(REVISIONS_KEPT).cloned().collect();
		assert_eq!(known, newest, "after {edit} edits");
	}

	let before = published(&bench.store())?;
	recipe["steps"][1]["roughness"] = json!(0.99);
	recipe["steps"][0]["arcDeg"]["sweep"] = json!(90);
	bench.run(&recipe).expect_err("a wall of another size");
	assert!(
		published(&bench.store())? == before,
		"a failed edit changed a revision"
	);
	Ok(())
}

// What somebody may leave in a revision, by the name of the thing they left.
fn leave(folder: &Path, what: &str) -> Result<()> {
	const MODEL: &str = "house_wall_right.glb";
	let model = folder.join(MODEL);
	let record = folder.join("revision.json");
	let used = fs::metadata(&record)?.modified()?;

	match what {
		"a model" => fs::write(folder.join("personal.glb"), "my model")?,
		"a texture" => fs::write(folder.join("personal.ktx2"), "my texture")?,
		"a folder named as a model" => {
			fs::create_dir(folder.join("personal.glb"))?;
			fs::write(folder.join("personal.glb").join("plan.md"), "my plan")?;
		}
		"a folder in place of the model" => {
			fs::remove_file(&model)?;
			fs::create_dir(&model)?;
			fs::write(model.join("plan.md"), "my plan")?;
		}
		"a changed model" => {
			let mut bytes = fs::read(&model)?;
			*bytes.last_mut().context("a model")? ^= 1;
			fs::write(&model, bytes)?;
		}
		"a note in the record" => {
			let mut noted = parsed(&fs::read_to_string(&record)?);
			noted["note"] = json!("the one that Ada liked");
			fs::write(&record, noted.to_string())?;
		}
		"another layout of the record" => {
			let same = parsed(&fs::read_to_string(&record)?);
			fs::write(&record, format!("{same:#}"))?;
		}
		"a record of their own" => fs::write(&record, "my revisions")?,
		_ => anyhow::bail!("nobody leaves {what}"),
	}

	// A record dates its revision. This one stays as old as it was, and first to go.
	let record = fs::File::options().write(true).open(record)?;
	Ok(record.set_modified(used)?)
}

// Publishes one edit after another until `count` of them are there, oldest first.
pub(crate) fn publish_edits(bench: &Bench, edits: std::ops::Range<usize>) -> Result<Vec<PathBuf>> {
	let mut recipe = untextured(WALL);
	let mut made = Vec::new();

	for edit in edits {
		recipe["steps"][1]["roughness"] = json!(edit as f64 / 64.);
		let reply = run_out(&bench.recipe(&recipe)?, &bench.store())?;
		made.push(bench.revision(&reply)?);
	}

	Ok(made)
}

// Real runs push old revisions out of a full store. One goes only while it is what a run
// published and nothing more, whatever is in it and whatever that is called.
#[test]
fn eviction_takes_only_what_a_run_published() -> Result<()> {
	const LEFT: [&str; 8] = [
		"a model",
		"a texture",
		"a folder named as a model",
		"a folder in place of the model",
		"a changed model",
		"a note in the record",
		"another layout of the record",
		"a record of their own",
	];
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..REVISIONS_KEPT)?;
	let (theirs, ours) = made.split_at(LEFT.len());

	for (folder, what) in theirs.iter().zip(LEFT) {
		leave(folder, what)?;
	}

	// Folders that no run made, under names that one could have given.
	let revisions = bench.store().join("revisions");
	let unrecorded = revisions.join("0123456789abcdef");
	fs::create_dir(&unrecorded)?;
	fs::write(unrecorded.join("personal.glb"), "my model")?;
	fs::write(unrecorded.join("personal.ktx2"), "my texture")?;
	fs::create_dir(revisions.join("00000000000000ab"))?;
	// And a copy of a revision, under a name that is not the one its record gives.
	let copy = revisions.join("00000000000000cd");
	fs::create_dir(&copy)?;

	for path in files(&ours[0])?.into_keys() {
		fs::copy(&path, copy.join(path.file_name().context("a file")?))?;
	}

	let before = files(&revisions)?;

	// Every run has room to make, and only `ours` can make it: two of them are named by
	// `head` at first, and newer ones later.
	let newer = publish_edits(&bench, REVISIONS_KEPT..REVISIONS_KEPT + 12)?;
	let after = files(&revisions)?;

	let lost: Vec<_> = before
		.iter()
		.filter(|(path, digest)| after.get(*path) != Some(digest))
		.filter_map(|(path, _)| path.parent())
		.filter(|folder| !ours.iter().any(|made| made == folder))
		.map(|folder| {
			let left = theirs.iter().zip(LEFT).find(|(made, _)| made == &folder);
			left.map_or_else(|| folder.display().to_string(), |(_, what)| what.to_owned())
		})
		.collect();
	assert_eq!(lost, Vec::<String>::new());
	assert!(revisions.join("00000000000000ab").is_dir());

	// The rest went in the order it came, and the count held. The copy counts: whoever
	// reads the store finds a record in it.
	let known: BTreeSet<_> = Store::open(&bench.store())?.known()?.into_iter().collect();
	assert_eq!(known.len(), REVISIONS_KEPT);
	let newest = &newer[newer.len() + 1 - ours.len()..];
	let stays = theirs.iter().chain(newest).chain([&copy]);
	let named = stays.map(|path| path.file_name().and_then(|name| name.to_str()));
	let named: Option<BTreeSet<_>> = named.map(|name| name.map(str::to_owned)).collect();
	assert_eq!(Some(known), named);
	Ok(())
}

// The files in a folder, named from there.
fn inside(folder: &Path) -> Result<BTreeMap<PathBuf, String>> {
	files(folder)?
		.into_iter()
		.map(|(path, digest)| Ok((path.strip_prefix(folder)?.to_owned(), digest)))
		.collect()
}

// A run chooses a revision, moves it out of sight and removes its files. Somebody may write
// there all the while: by its path until it moves, and from inside it after that. What they
// put there is theirs, and is where they put it once the run is done, and after the next.
#[test]
fn what_comes_to_a_revision_that_is_going_goes_back() -> Result<()> {
	const LATE: [&str; 6] = [
		"a model",
		"a texture",
		"a folder named as a model",
		"a folder in place of the model",
		"a changed model",
		"a note in the record",
	];
	let bench = Bench::new()?;
	let mut edit = REVISIONS_KEPT;
	publish_edits(&bench, 1..edit)?;
	let store = Store::open(&bench.store())?;
	let mut theirs = Vec::new();

	for (what, moved) in LATE.iter().flat_map(|what| [(what, false), (what, true)]) {
		let when = format!("{what}, {}", if moved { "moved" } else { "chosen" });
		publish_edits(&bench, edit..edit + 1)?;
		edit += 1;
		assert_eq!(store.known()?.len(), REVISIONS_KEPT, "{when}");
		let mut came = None;
		let writer = store.lock()?;
		writer.make_room(|oldest| {
			if came.is_some() {
				return writer.clear(&writer.hide(oldest)?);
			}

			let published = inside(oldest).expect("a revision");

			if !moved {
				leave(oldest, what).expect("something of theirs");
			}

			let gone = writer.hide(oldest)?;
			let hidden = gone.join(oldest.file_name().expect("the name of a revision"));
			assert!(!oldest.exists(), "{when}");

			if moved {
				leave(&hidden, what).expect("something of theirs");
			}

			let mut left = inside(&hidden).expect("a hidden revision");
			let record = Path::new("revision.json");

			// A record that somebody changed proves nothing, so it all stays. Otherwise
			// what a run published goes.
			if left.get(record) == published.get(record) {
				left.retain(|path, digest| published.get(path) != Some(digest));
				assert_eq!(left.len(), 1, "{when}");
			}

			writer.clear(&gone)?;
			assert!(!gone.exists(), "{when}");
			came = Some((oldest.to_owned(), left));
			Ok(())
		})?;

		// One with a record of theirs still counts. Another one went for it.
		assert_eq!(store.known()?.len(), REVISIONS_KEPT - 1, "{when}");
		let (revision, left) = came.with_context(|| format!("nothing had to go: {when}"))?;
		assert_eq!(inside(&revision)?, left, "{when}");
		theirs.push((when, revision, left));
	}

	publish_edits(&bench, edit..edit + 3)?;
	assert_eq!(store.known()?.len(), REVISIONS_KEPT);

	for (when, revision, left) in theirs {
		assert_eq!(inside(&revision)?, left, "{when}, and some runs later");
	}

	Ok(())
}

// A run can die while it removes a revision that somebody just wrote to. The next one goes
// on from there, whichever file was the last to go, and puts back what is theirs.
#[test]
fn what_came_to_a_revision_goes_back_after_a_crash() -> Result<()> {
	const ORDER: [&str; 3] = [
		"house_wall_right.glb",
		"house_wall_right_lod1.glb",
		"revision.json",
	];
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..ORDER.len() + 4)?;
	let store = Store::open(&bench.store())?;
	let leftovers = || -> Result<Vec<String>> {
		let mut left = names(&bench.store())?;
		left.retain(|name| name.starts_with("gone-"));
		Ok(left.into_iter().collect())
	};
	let note: BTreeMap<_, _> = [(PathBuf::from("notes.md"), sha256(b"mine"))].into();

	for removed in 0..=ORDER.len() {
		let gone = store.lock()?.hide(&made[removed])?;
		let hidden = gone.join(made[removed].file_name().context("a revision")?);
		fs::write(hidden.join("notes.md"), "mine")?;

		for file in &ORDER[..removed] {
			fs::remove_file(hidden.join(file))?;
		}

		let edit = 20 + removed;
		publish_edits(&bench, edit..edit + 1)?;
		assert_eq!(inside(&made[removed])?, note, "{removed} were removed");
		assert_eq!(leftovers()?, Vec::<String>::new());
	}

	// Somebody made a folder in its place since. Both stay, and the note comes back once
	// that folder is out of its way.
	let taken = &made[ORDER.len() + 1];
	let gone = store.lock()?.hide(taken)?;
	let hidden = gone.join(taken.file_name().context("a revision")?);
	fs::write(hidden.join("notes.md"), "mine")?;
	fs::create_dir(taken)?;
	fs::write(taken.join("plan.md"), "my plan")?;
	publish_edits(&bench, 30..32)?;
	assert_eq!(inside(&hidden)?, note);
	assert_eq!(names(taken)?, ["plan.md".to_owned()].into());
	fs::rename(taken, bench.root.path().join("plan"))?;
	publish_edits(&bench, 32..33)?;
	assert_eq!(inside(taken)?, note);
	assert_eq!(leftovers()?, Vec::<String>::new());

	// Without the record nothing tells what a run published, so all of it stays.
	let gone = store.lock()?.hide(taken)?;
	let unknown = gone.join("gone");
	fs::rename(
		gone.join(taken.file_name().context("a revision")?),
		&unknown,
	)?;
	fs::write(unknown.join("house_wall_right.glb"), "a model")?;
	let before = inside(&gone)?;
	publish_edits(&bench, 33..34)?;
	assert_eq!(inside(&gone)?, before);
	Ok(())
}

// A revision whose record somebody changed while it was going is one again when it is put
// back. In a full store it would be one too many, so it waits until there is room. What is
// no revision does not.
#[test]
fn what_is_put_back_is_never_one_too_many() -> Result<()> {
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..REVISIONS_KEPT)?;
	let store = Store::open(&bench.store())?;
	let gone = store.lock()?.hide(&made[0])?;
	let hidden = gone.join(made[0].file_name().context("a revision")?);
	leave(&hidden, "a note in the record")?;
	let theirs = inside(&hidden)?;

	// The store fills up while something else is in the place of both.
	let noted = store.lock()?.hide(&made[1])?;
	let hidden_note = noted.join(made[1].file_name().context("a revision")?);
	fs::write(hidden_note.join("notes.md"), "mine")?;
	fs::create_dir(&made[0])?;
	fs::create_dir(&made[1])?;
	publish_edits(&bench, 20..22)?;
	fs::remove_dir(&made[0])?;
	fs::remove_dir(&made[1])?;
	assert_eq!(store.known()?.len(), REVISIONS_KEPT);
	publish_edits(&bench, 21..22)?;
	assert_eq!(store.known()?.len(), REVISIONS_KEPT);
	assert_eq!(inside(&hidden)?, theirs);
	assert_eq!(names(&made[1])?, ["notes.md".to_owned()].into());

	fs::remove_dir_all(&made[2])?;
	publish_edits(&bench, 21..22)?;
	assert_eq!(store.known()?.len(), REVISIONS_KEPT);
	assert_eq!(inside(&made[0])?, theirs);
	assert!(!gone.exists());
	Ok(())
}

// Somebody moves a revision to another disk and leaves a link, just after a run chose it.
// The link goes back, and the run removes nothing of what it leads to.
#[cfg(unix)]
#[test]
fn a_link_that_takes_the_place_of_a_revision_goes_back() -> Result<()> {
	let bench = Bench::new()?;
	let revision = publish_edits(&bench, 0..REVISIONS_KEPT)?.remove(0);
	let store = Store::open(&bench.store())?;
	let writer = store.lock()?;
	let elsewhere = bench.root.path().join("elsewhere").join("0123456789abcdef");
	fs::create_dir_all(elsewhere.parent().context("a folder")?)?;
	fs::rename(&revision, &elsewhere)?;
	std::os::unix::fs::symlink(&elsewhere, &revision)?;
	let before = files(&elsewhere)?;
	let gone = writer.hide(&revision)?;
	writer.clear(&gone)?;
	assert!(revision.is_symlink());
	assert_eq!(files(&elsewhere)?, before);
	drop(writer);

	// Nor is a link a leftover, even under the name of one.
	std::os::unix::fs::symlink(elsewhere.parent().context("a folder")?, &gone)?;
	publish_edits(&bench, 20..22)?;
	assert!(revision.is_symlink() && gone.is_symlink());
	assert_eq!(files(&elsewhere)?, before);
	assert_eq!(store.known()?.len(), REVISIONS_KEPT);
	Ok(())
}

// A store in which every older revision holds somebody's notes has no room to make. The
// edit is refused and told what to move, and the next one goes through once that is done.
#[test]
fn a_store_that_can_drop_nothing_refuses_another_revision() -> Result<()> {
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..REVISIONS_KEPT)?;
	let [older @ .., previous, current] = made.as_slice() else {
		anyhow::bail!("a full store");
	};

	for folder in older {
		fs::write(folder.join("notes.md"), format!("on {}", folder.display()))?;
	}

	let before = published(&bench.store())?;
	let mut recipe = untextured(WALL);
	recipe["steps"][1]["roughness"] = json!(0.9);
	let edit = bench.recipe(&recipe)?;

	// Without notes of their own, the two that `head` names are still not the ones to go.
	for noted in [false, true] {
		if noted {
			fs::write(previous.join("notes.md"), "on the previous one")?;
			fs::write(current.join("notes.md"), "on the current one")?;
		}

		let before = published(&bench.store())?;
		let failure = run_out(&edit, &bench.store()).expect_err("a store without room");
		let detail = failure.detail();
		let first = older[0].join("notes.md");
		assert_eq!(detail.code, Code::LimitExceeded, "{failure}");
		assert_eq!(detail.measured, Some(json!(REVISIONS_KEPT + 1)));
		assert_eq!(detail.allowed, Some(json!([0, REVISIONS_KEPT])));
		assert!(
			detail.next.contains(&first.display().to_string()),
			"{failure}"
		);
		assert!(
			published(&bench.store())? == before,
			"a refused edit changed what is published"
		);
		let status = bench.ask(&Query::Status)?;
		assert_eq!(status["lastRun"]["error"]["code"], "limit-exceeded");
	}

	// What is there already can still be asked for.
	recipe["steps"][1]["roughness"] = json!((REVISIONS_KEPT - 1) as f64 / 64.);
	let same = run_out(&bench.recipe(&recipe)?, &bench.store())?;
	assert_eq!(same["unchanged"], true);

	// Any one will do, so this is not the oldest.
	let kept = bench.root.path().join("notes.md");
	fs::rename(older[5].join("notes.md"), &kept)?;
	recipe["steps"][1]["roughness"] = json!(0.9);
	let reply = run_out(&bench.recipe(&recipe)?, &bench.store())?;
	assert_eq!(bench.revision(&reply)?.parent(), current.parent());
	assert_eq!(
		Some(reply["previous"].as_str().context("a previous revision")?),
		current.file_name().and_then(|name| name.to_str())
	);
	assert!(!older[5].exists(), "the one that was cleared");
	assert_eq!(Store::open(&bench.store())?.known()?.len(), REVISIONS_KEPT);
	assert_eq!(
		fs::read_to_string(kept)?,
		format!("on {}", older[5].display())
	);
	let after = published(&bench.store())?;
	let lost: Vec<_> = before
		.iter()
		.filter(|(path, digest)| path.is_absolute() && after.get(*path) != Some(digest))
		.filter(|(path, _)| !path.starts_with(&older[5]))
		.collect();
	assert_eq!(lost, Vec::<(&PathBuf, &String)>::new());

	// A store that came to hold one too many has to drop two. With one that can go it is
	// refused like any other, and that one is not dropped for nothing.
	fs::remove_file(older[6].join("notes.md"))?;
	let extra = bench.store().join("revisions").join("00000000000000cd");
	fs::create_dir(&extra)?;
	fs::copy(current.join("revision.json"), extra.join("revision.json"))?;
	let before = published(&bench.store())?;
	recipe["steps"][1]["roughness"] = json!(0.95);
	let edit = bench.recipe(&recipe)?;
	let failure = run_out(&edit, &bench.store()).expect_err("one of two can go");
	assert_eq!(failure.detail().code, Code::LimitExceeded, "{failure}");
	assert_eq!(failure.detail().measured, Some(json!(REVISIONS_KEPT + 2)));
	assert_eq!(published(&bench.store())?, before);
	fs::remove_dir_all(&extra)?;
	run_out(&edit, &bench.store())?;
	assert!(!older[6].exists(), "the only one that could go");
	Ok(())
}

// A folder may have the very name of the revision that a run is about to publish. Without
// a record it is not that revision, and it is not the run's to replace.
#[test]
fn a_folder_in_the_place_of_a_revision_is_left_there() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	bench.run(&recipe)?;
	recipe["steps"][1]["roughness"] = json!(0.5);
	let path = bench.recipe(&recipe)?;
	let planned = evaluate::check(&path, Choice::Direct)?;
	let taken = bench.revision(&planned)?;
	fs::create_dir(&taken)?;
	fs::write(taken.join("personal.glb"), "my model")?;
	let before = published(&bench.store())?;
	let failure = run_out(&path, &bench.store()).expect_err("a folder without a record");
	assert_eq!(failure.detail().code, Code::InvalidStore, "{failure}");
	assert!(
		failure.detail().next.contains(&taken.display().to_string()),
		"{failure}"
	);
	assert_eq!(published(&bench.store())?, before);

	fs::rename(&taken, bench.root.path().join("mine"))?;
	assert_eq!(
		run_out(&path, &bench.store())?["revision"],
		planned["revision"]
	);
	assert_eq!(
		fs::read(bench.root.path().join("mine").join("personal.glb"))?,
		b"my model"
	);
	Ok(())
}

// What cannot be looked at is not debris, and may be a revision. So the run says what it
// could not read, and leaves it where it is.
#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_read_is_left_there() -> Result<()> {
	use std::os::unix::fs::{PermissionsExt, symlink};
	let bench = Bench::new()?;
	publish_edits(&bench, 0..1)?;
	let revisions = bench.store().join("revisions");
	let unread = |outcome: Result<Vec<PathBuf>>, folder: &Path| -> Result<()> {
		let error = outcome.expect_err("a run that could not count the revisions");
		let failure = error.downcast_ref::<Failure>().context("a failure")?;
		assert_eq!(failure.detail().code, Code::Io, "{failure}");
		let named = folder.display().to_string();
		assert!(failure.detail().message.contains(&named), "{failure}");
		Ok(())
	};

	// Nobody can follow a link to itself.
	let looped = revisions.join("0123456789abcdef");
	let link = looped.join("revision.json");
	fs::create_dir(&looped)?;
	symlink("revision.json", &link)?;
	fs::write(looped.join("personal.glb"), "my model")?;
	unread(publish_edits(&bench, 1..2), &looped)?;
	assert!(link.is_symlink());
	fs::remove_file(link)?;
	publish_edits(&bench, 1..2)?;
	assert_eq!(fs::read(looped.join("personal.glb"))?, b"my model");

	// A folder may keep this process out, unless an administrator runs it.
	let closed = revisions.join("fedcba9876543210");
	fs::create_dir(&closed)?;
	fs::write(closed.join("personal.glb"), "my model")?;
	fs::set_permissions(&closed, fs::Permissions::from_mode(0o666))?;
	let kept_out = fs::metadata(closed.join("personal.glb")).is_err();
	let outcome = publish_edits(&bench, 2..3);
	fs::set_permissions(&closed, fs::Permissions::from_mode(0o755))?;
	assert_eq!(fs::read(closed.join("personal.glb"))?, b"my model");

	if kept_out {
		unread(outcome, &closed)?;
	} else {
		outcome?;
	}

	Ok(())
}

// Somebody who moves results elsewhere and leaves links to them can still ask for them,
// and a run that makes room removes neither the links nor what they lead to.
#[cfg(unix)]
#[test]
fn a_link_in_a_store_is_left_there() -> Result<()> {
	use std::os::unix::fs::symlink;
	let bench = Bench::new()?;
	let made = publish_edits(&bench, 0..3)?;
	let elsewhere = bench.root.path().join("elsewhere");
	fs::create_dir(&elsewhere)?;
	let moved = [
		made[0].clone(),
		made[1].join("revision.json"),
		made[2].join("house_wall_right.glb"),
	];

	for (n, path) in moved.iter().enumerate() {
		let target = elsewhere.join(n.to_string());
		fs::rename(path, &target)?;
		symlink(&target, path)?;
	}

	let before = (files(&elsewhere)?, files(&made[1])?, files(&made[2])?);
	publish_edits(&bench, 3..REVISIONS_KEPT + 6)?;
	let after = (files(&elsewhere)?, files(&made[1])?, files(&made[2])?);
	assert_eq!(after, before);
	let known = Store::open(&bench.store())?.known()?;
	assert_eq!(known.len(), REVISIONS_KEPT);

	for (path, folder) in moved.iter().zip(&made) {
		assert!(path.is_symlink(), "{}", path.display());
		let id = folder.file_name().and_then(|name| name.to_str());
		let answer = bench.ask_about(id, &Query::Summary)?;
		assert_eq!(answer["revision"].as_str(), id);
	}

	Ok(())
}

// The cache gives up step results that it can prove. A name is not proof: these have the
// form of one, or the exact name of one, and hold something else.
#[test]
fn a_full_cache_takes_only_step_results() -> Result<()> {
	let bench = Bench::new()?;
	publish_edits(&bench, 0..1)?;
	let cache = bench.store().join("cache");
	let ours = names(&cache)?;
	let key = sha256(b"somebody else's");
	let damaged = cache.join(ours.first().context("a step result")?);
	let mut bytes = fs::read(&damaged)?;
	*bytes.last_mut().context("a step result")? ^= 1;
	fs::write(&damaged, &bytes)?;

	for name in [
		format!("render-{key}"),
		format!("my-mesh-{key}"),
		format!("-{key}"),
		format!("mesh-{key}"),
		format!("mesh-{key}.glb"),
		format!("texture-{}", key.to_uppercase()),
	] {
		fs::write(cache.join(name), "mine, and longer than a digest is")?;
	}

	// A sound step result that somebody put aside, under a name of their own.
	let sound = ours.last().context("a step result")?;
	fs::copy(cache.join(sound), cache.join(format!("backup-{key}")))?;

	// Shorter than a digest, and nothing at all.
	fs::write(cache.join(format!("mesh-{}", sha256(b"short"))), "mine")?;
	fs::write(cache.join(format!("mesh-{}", sha256(b"empty"))), "")?;
	let folder = cache.join(format!("texture-{}", sha256(b"my folder")));
	fs::create_dir(&folder)?;
	fs::write(folder.join("plan.md"), "my plan")?;
	let mut before = files(&cache)?;

	let mut full = Store::open(&bench.store())?;
	full.cache_bytes = 0;
	full.lock()?.sweep()?;
	before.retain(|path, _| {
		let name = path.file_name().and_then(|name| name.to_str());
		*path == damaged || !name.is_some_and(|name| ours.contains(name))
	});
	assert_eq!(files(&cache)?, before);
	assert_eq!(ours.len(), 2, "one of two step results was sound, and went");

	// Once they are out of the way, the cache works as it did.
	fs::remove_file(&damaged)?;
	publish_edits(&bench, 1..2)?;
	assert!(ours.is_subset(&names(&cache)?));
	Ok(())
}

// Equal names are equal bytes, so a revision that is already there is the one being
// published, whoever put it there.
#[test]
fn a_revision_that_is_there_is_published() -> Result<()> {
	let root = tempfile::tempdir()?;
	let store = Store::create(root.path())?;
	let writer = store.lock()?;
	writer.publish(writer.stage()?, "0123456789abcdef", &json!({"by": "first"}))?;
	writer.publish(
		writer.stage()?,
		"0123456789abcdef",
		&json!({"by": "second"}),
	)?;
	let record = store.folder("0123456789abcdef").join("revision.json");
	assert_eq!(parsed(&fs::read_to_string(record)?), json!({"by": "first"}));
	let left = names(root.path())?;
	assert!(
		left.iter().all(|name| !name.starts_with("stage-")),
		"{left:?}"
	);
	Ok(())
}

// Two agents edit the same revision. The first to run publishes. The second is told
// that its parent was replaced, and nothing of its edit is published over the first.
#[test]
fn an_edit_from_a_replaced_revision_is_told_so() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	let fresh = bench
		.run_from(&recipe, Some("0123456789abcdef"))
		.expect_err("a parent in an empty store");
	assert_eq!(fresh.detail().code, Code::ParentMoved);
	assert_eq!(fresh.detail().measured, Some(Value::Null));

	let first = bench.run(&recipe)?;
	let parent = first["revision"].as_str().context("a revision")?;
	recipe["steps"][1]["roughness"] = json!(0.5);
	let winner = bench.run_from(&recipe, Some(parent))?;
	let before = published(&bench.store())?;

	let mut other = untextured(WALL);
	other["steps"][1]["colourFactor"] = json!([0.2, 0.2, 0.2]);
	let failure = bench
		.run_from(&other, Some(parent))
		.expect_err("the slower edit");
	let detail = failure.detail();
	assert_eq!(detail.code, Code::ParentMoved);
	assert_eq!(detail.measured, Some(winner["revision"].clone()));
	assert_eq!(detail.allowed, Some(json!(parent)));
	let current = winner["revision"].as_str().context("a revision")?;
	assert!(
		detail.next.contains(&format!("--parent {current}")),
		"{failure}"
	);
	assert!(
		detail.next.contains(&format!("changes --from {parent}")),
		"{failure}"
	);
	assert_eq!(published(&bench.store())?, before);
	assert_eq!(
		bench.ask(&Query::Status)?["lastRun"]["error"]["code"],
		"parent-moved"
	);

	// Merged onto what won, and named by the start of its name, the edit publishes.
	other["steps"][1]["roughness"] = json!(0.5);
	let merged = bench.run_from(&other, Some(&current[..8]))?;
	assert_eq!(merged["previous"], json!(current));
	Ok(())
}

// Every first word gets one JSON reply, also one that is no command at all.
#[test]
fn a_mistyped_command_is_answered() {
	let words = |words: &[&str]| {
		words
			.iter()
			.map(|word| (*word).to_owned())
			.collect::<Vec<_>>()
	};
	let mistyped = cli::reply(&words(&["chekc", "recipe.json"]), &[], &FIXED)
		.expect("a reply")
		.expect_err("no such command");
	assert_eq!(mistyped.detail().code, Code::Usage);
	let known = mistyped.detail().allowed.as_ref().expect("the commands");
	assert!(
		known
			.as_array()
			.is_some_and(|known| known.contains(&json!("check")))
	);
	assert!(
		known
			.as_array()
			.is_some_and(|known| known.contains(&json!("stone")))
	);
	let none = cli::reply(&[], &[], &FIXED).expect("a reply");
	assert_eq!(none.expect_err("no command").detail().code, Code::Usage);
	assert!(cli::reply(&words(&["stone", "out"]), &[], &FIXED).is_none());
}

// A spindle with a groove round its middle, as radius and height of each row. The
// groove hides part of the sky from the points in it, and how much depends on how far
// above the surface each ray starts.
const GROOVED: [[f64; 2]; 7] = [
	[0., 0.],
	[0.3, 0.1],
	[0.3, 0.4],
	[0.1, 0.5],
	[0.3, 0.6],
	[0.3, 0.9],
	[0., 1.],
];

// A power of two scales every number of a surface exactly, so a ray that starts at the
// same share of the size hits and misses the same triangles: the samples are equal, not
// close. A start at a fixed distance is deep in the groove of a large spindle and far
// out of a small one.
#[test]
fn visibility_does_not_depend_on_size() -> Result<()> {
	let samples = |scale: f64| -> Result<Vec<f32>> {
		let rows: Vec<_> = GROOVED
			.iter()
			.enumerate()
			.map(|(row, [radius, height])| {
				json!({
					"radiusM": radius * scale,
					"heightM": height * scale,
					"v": row as f64 / (GROOVED.len() - 1) as f64,
				})
			})
			.collect();
		let mut recipe = parsed(SPINDLE);
		recipe["steps"][0]["profile"]["levels"] = json!([{"segments": 12, "rows": rows}]);
		let recipe = Recipe::parse(&recipe.to_string())?;
		let mesh = recipe.resolve()?[0]
			.shape
			.revolve()
			.context("a revolve")?
			.build(0)
			.ok()
			.context("a surface")?;
		Ok(kernel::visibility(&mesh))
	};
	let (seed, spindle, tower) = (samples(1. / 1024.)?, samples(1.)?, samples(16.)?);
	let hidden = spindle.iter().filter(|&&sample| sample < 0.75).count();
	assert!(
		hidden >= 12,
		"the groove hides the sky from {hidden} points"
	);
	assert_eq!(seed, spindle, "1 mm tall and 1 m tall");
	assert_eq!(tower, spindle, "16 m tall and 1 m tall");
	Ok(())
}

// The recipe modules stay general: an asset is named by a recipe, never by them.
#[test]
fn recipe_modules_name_no_asset() {
	// Every word that a fixture gives to a step, a file, a node or a material, less the
	// words that the recipe format itself uses for an encoding.
	let mut words: BTreeSet<String> = ["stone", "wall", "pebble", "house", "beach", "pigment"]
		.map(str::to_owned)
		.into();

	for fixture in [STONE, WALL, crate::repro::PORTRAIT_RECIPE] {
		let recipe = parsed(fixture);
		let steps = recipe["steps"].as_array().expect("steps").iter();
		let outputs = recipe["outputs"].as_array().expect("outputs");
		let nodes = outputs.iter().map(|output| &output["nodes"][0]);
		let named = steps
			.flat_map(|step| [&step["id"], &step["name"], &step["file"]])
			.chain(outputs.iter().map(|output| &output["file"]))
			.chain(nodes.map(|node| &node["name"]));

		for name in named.filter_map(Value::as_str) {
			let stem = name.split('.').next().unwrap_or_default();
			words.extend(stem.split('_').map(str::to_lowercase));
		}
	}

	for format in ["colour", "normal", "visibility", "right"] {
		words.remove(format);
	}

	assert!(words.len() >= 10, "{words:?}");

	for (module, source) in [
		("advice", include_str!("advice.rs")),
		("basis", include_str!("basis.rs")),
		("bench", include_str!("bench.rs")),
		("block", include_str!("block.rs")),
		("bc5", include_str!("block/bc5.rs")),
		("bc7", include_str!("block/bc7.rs")),
		("bvh", include_str!("bvh.rs")),
		("camera", include_str!("camera.rs")),
		("cli", include_str!("cli.rs")),
		("codec", include_str!("codec.rs")),
		("dense", include_str!("dense.rs")),
		("describe", include_str!("describe.rs")),
		("digest", include_str!("digest.rs")),
		("evaluate", include_str!("evaluate.rs")),
		("failure", include_str!("failure.rs")),
		("fit", include_str!("fit.rs")),
		("ktx2", include_str!("ktx2.rs")),
		("lens", include_str!("lens.rs")),
		("outline", include_str!("outline.rs")),
		("package", include_str!("package.rs")),
		("picture", include_str!("picture.rs")),
		("pins", include_str!("pins.rs")),
		("query", include_str!("query.rs")),
		("recipe", include_str!("recipe.rs")),
		("revolve", include_str!("revolve.rs")),
		("seen", include_str!("seen.rs")),
		("serve", include_str!("serve.rs")),
		("session", include_str!("session.rs")),
		("solving", include_str!("solving.rs")),
		("spread", include_str!("spread.rs")),
		("store", include_str!("store.rs")),
		("strict", include_str!("strict.rs")),
		("studio", include_str!("studio.rs")),
		("trace", include_str!("trace.rs")),
		("verify", include_str!("verify.rs")),
		("warp", include_str!("warp.rs")),
	] {
		let text = source.to_lowercase();
		let used: BTreeSet<_> = text.split(|c: char| !c.is_ascii_alphanumeric()).collect();

		for word in &words {
			assert!(
				!used.contains(word.as_str()),
				"{module}.rs mentions `{word}`"
			);
		}
	}
}

#[test]
fn described_examples_are_valid_recipes() -> Result<()> {
	let overview = crate::describe::answer(None, &crate::EXAMPLES)?;

	for example in overview["examples"].as_array().context("examples")? {
		Recipe::parse(&example["recipe"].to_string())?;
	}

	assert_eq!(overview["examples"].as_array().map(Vec::len), Some(3));
	let later = overview["recipe"]["laterVersions"]
		.as_str()
		.context("a promise")?;
	assert!(
		later.contains("reads a version 1 recipe as it stands"),
		"{later}"
	);
	assert!(crate::describe::answer(Some("revolve"), &[])?["fields"].is_object());

	for solving in ["fit", "warp"] {
		assert!(crate::describe::answer(Some(solving), &[])?["fields"].is_object());
	}

	assert!(crate::describe::answer(Some("lathe"), &[]).is_err());
	Ok(())
}

// A record holds what decided the revision beside what it published.
#[test]
fn a_revision_records_what_made_it() -> Result<()> {
	let bench = Bench::new()?;
	bench.run(&untextured(WALL))?;
	let summary = bench.ask(&Query::Summary)?;
	assert_eq!(summary["tool"]["name"], env!("CARGO_PKG_NAME"));
	assert_eq!(summary["tool"]["version"], env!("CARGO_PKG_VERSION"));
	assert_eq!(
		summary["tool"]["operations"],
		json!({
			"fit": pins::FIT.version, "glb": pins::GLB.version,
			"revolve": pins::REVOLVE.version, "texture": pins::TEXTURE.version,
			"warp": pins::WARP.version
		})
	);
	assert_eq!(summary["codec"], Value::Null, "no texture, so no encoder");
	assert_eq!(summary["inputs"], json!({}));
	Ok(())
}
