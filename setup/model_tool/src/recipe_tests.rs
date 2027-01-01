//! The two fixtures, run through the same commands an agent uses.
use crate::{
	DEFAULT_SEED, LEVELS, PIGMENT_FILES,
	evaluate::{self, Project, sha256},
	failure::{Code, Failure},
	glb, kernel,
	query::{self, Query},
	recipe::Recipe,
	stone,
	store::Store,
	texture,
};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
	collections::BTreeMap,
	fs,
	path::{Path, PathBuf},
};

const STONE: &str = include_str!("../recipes/beach_stone/recipe.json");
const STONE_LOCK: &str = include_str!("../recipes/beach_stone/inputs.lock.json");
const WALL: &str = include_str!("../recipes/house_wall/recipe.json");
const UV1_OFFSET: usize = 48;
const PLANTED: f32 = 0.123;

/// A recipe in a folder of its own, with a store beside it.
struct Bench {
	root: tempfile::TempDir,
}

impl Bench {
	fn new() -> Result<Self> {
		Ok(Self {
			root: tempfile::tempdir()?,
		})
	}

	fn recipe(&self, recipe: &Value) -> Result<PathBuf> {
		let path = self.root.path().join("recipe.json");
		fs::write(&path, recipe.to_string())?;
		Ok(path)
	}

	fn store(&self) -> PathBuf {
		self.root.path().join("store")
	}

	fn run(&self, recipe: &Value) -> std::result::Result<Value, Failure> {
		let path = self.recipe(recipe).expect("a writable scratch folder");
		evaluate::run(&path, &self.store())
	}

	fn ask(&self, query: &Query) -> std::result::Result<Value, Failure> {
		query::answer(&Store::open(&self.store())?, None, query)
	}

	// The fixture's generator writes the pixels that the committed lock names.
	fn with_pigment(self) -> Result<Self> {
		fs::write(self.root.path().join("inputs.lock.json"), STONE_LOCK)?;

		for (file, pixels) in PIGMENT_FILES.into_iter().zip(stone::maps(DEFAULT_SEED)) {
			fs::write(self.root.path().join(file), pixels.as_flattened())?;
		}

		Ok(self)
	}
}

fn parsed(text: &str) -> Value {
	serde_json::from_str(text).expect("a fixture is JSON")
}

// Texture encoding needs KTX-Software. Everything else is proved without it, on the
// same recipe with its textures taken away.
fn untextured(text: &str) -> Value {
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

fn files(folder: &Path) -> Result<BTreeMap<PathBuf, String>> {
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

// What a reader of the store can reach: the pointer and every published revision.
fn published(store: &Path) -> Result<BTreeMap<PathBuf, String>> {
	let mut found = files(&store.join("revisions"))?;
	found.insert(
		"head.json".into(),
		sha256(&fs::read(store.join("head.json"))?),
	);
	Ok(found)
}

fn refused(recipe: &Value) -> Failure {
	Recipe::parse(&recipe.to_string()).expect_err("the recipe must be refused")
}

#[test]
fn stone_recipe_gives_the_models_of_the_fixed_command() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let project = Project::load(&bench.recipe(&parsed(STONE))?)?;

	for (output, (file, segments, sections, _)) in project.recipe.outputs.iter().zip(LEVELS) {
		let fixed = glb::encode(&kernel::rings(segments, sections, stone::point)?);
		let model = project.model(output, &project.buffers(output)?);
		assert_eq!(output.file, file);
		assert_eq!(sha256(&model), sha256(&fixed), "{file} differs");
	}

	Ok(())
}

#[test]
#[ignore = "requires KTX-Software 4.4.2 on PATH"]
fn stone_recipe_gives_the_five_files_of_the_fixed_command() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let fixed = bench.root.path().join("fixed");
	crate::export(&fixed, DEFAULT_SEED)?;
	let reply = bench.run(&parsed(STONE))?;
	let folder = bench
		.store()
		.join("revisions")
		.join(reply["revision"].as_str().context("id")?);
	let names = LEVELS.map(|level| level.0).into_iter();

	for file in names.chain(texture::MAPS.map(texture::Map::name)) {
		let (ours, theirs) = (fs::read(folder.join(file))?, fs::read(fixed.join(file))?);
		println!("{}  {file}", sha256(&ours));
		ensure!(ours == theirs, "{file} differs from the fixed command");
	}

	assert_eq!(files(&folder)?.len(), 6, "five files and the record");
	Ok(())
}

#[test]
fn wall_is_an_open_arc_of_the_same_operation() -> Result<()> {
	let bench = Bench::new()?;
	bench.run(&untextured(WALL))?;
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

#[test]
#[ignore = "requires KTX-Software 4.4.2 on PATH"]
fn wall_fixture_publishes_with_its_visibility_ramp() -> Result<()> {
	let bench = Bench::new()?;
	let reply = bench.run(&parsed(WALL))?;
	assert_eq!(
		reply["rebuilt"],
		json!(["visibility", "earth[0]", "earth[1]"])
	);
	let budget = bench.ask(&Query::Budget)?;
	assert_eq!(budget["withinBudget"], true);
	assert_eq!(budget["textures"][0]["file"], "prop_visibility.ktx2");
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
		"multiply every `heightM` in level 1 of step `earth` by 0.887"
	);
	assert_eq!(published(&bench.store())?, before);
	let leftovers: Vec<_> = fs::read_dir(bench.store())?
		.filter_map(|entry| entry.ok()?.file_name().into_string().ok())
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
	let cache = bench.store().join("cache");
	let marked = PLANTED.to_le_bytes();

	for path in files(&cache)?.into_keys() {
		let mut bytes = fs::read(&path)?;
		let uv1 = 16 + UV1_OFFSET;
		ensure!(bytes[uv1..uv1 + 4] != marked, "the mark must be new");
		bytes[uv1..uv1 + 4].copy_from_slice(&marked);
		fs::write(path, bytes)?;
	}

	recipe["steps"][1]["roughness"] = json!(0.5);
	let second = bench.run(&recipe)?;
	assert_ne!(second["revision"], first["revision"]);
	assert_eq!(second["rebuilt"], json!([]));
	assert_eq!(second["reused"], json!(["earth[0]", "earth[1]"]));
	let folder = bench
		.store()
		.join("revisions")
		.join(second["revision"].as_str().context("id")?);

	for part in second["outputs"].as_array().context("outputs")? {
		let model = fs::read(folder.join(part["file"].as_str().context("file")?))?;
		let json_bytes = u32::from_le_bytes(model[12..16].try_into()?) as usize;
		let uv1 = 20 + json_bytes + 8 + UV1_OFFSET;
		assert_eq!(model[uv1..uv1 + 4], marked, "{} was rebuilt", part["file"]);
		let text = std::str::from_utf8(&model[20..20 + json_bytes])?;
		assert!(text.contains("\"roughnessFactor\":0.5"));
	}

	let changes = bench.ask(&Query::Changes { from: None })?;
	assert_eq!(
		changes["edits"],
		json!([{"path": "/steps/1/roughness", "from": 0.93, "to": 0.5}])
	);
	assert_eq!(changes["kept"], json!(["earth[0]", "earth[1]"]));
	assert_eq!(changes["changed"], json!(["plaster"]));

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
		json!([{"path": "/steps/0/profile/wear", "from": 0.81, "to": 0.8}])
	);
	assert_eq!(changes["changed"], json!(["pebble[0]", "pebble[1]"]));
	assert_eq!(changes["kept"], json!(["skin"]));
	assert_eq!(
		changes["changedFiles"],
		json!(["beach_stone.glb", "beach_stone_lod1.glb"])
	);
	// A softer outline moves the surface by microns: the area and the exact bounds
	// change, while the counts and the size to a tenth of a millimetre stay.
	let moved = &changes["measures"][0];
	assert_eq!(moved["file"], "beach_stone.glb");
	let names: Vec<_> = moved.as_object().context("a measure")?.keys().collect();
	assert_eq!(names, ["areaM2", "boundsM", "file"]);
	assert!(moved["areaM2"][0].as_f64() < moved["areaM2"][1].as_f64());
	Ok(())
}

/// What is wrong, the edit that makes it so, and the code and field of the refusal.
type Case = (&'static str, fn(&mut Value), Code, Option<&'static str>);

#[test]
fn recipes_refuse_what_they_do_not_know() {
	let stone = untextured(STONE);
	let cases: [Case; 13] = [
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
			"a field of a step",
			|r| r["steps"][0]["profile"]["wearr"] = json!(1),
			Code::InvalidRecipe,
			Some("steps[0]"),
		),
		(
			"an operation",
			|r| r["steps"][0]["op"] = json!("extrude"),
			Code::InvalidRecipe,
			Some("steps[0]"),
		),
		(
			"a field of an output",
			|r| r["outputs"][0]["scale"] = json!(2),
			Code::InvalidRecipe,
			Some("outputs[0]"),
		),
		(
			"a material that is not a step",
			|r| r["outputs"][0]["material"] = json!("gold"),
			Code::UnknownReference,
			Some("outputs[0].material"),
		),
		(
			"a level that the step lacks",
			|r| r["outputs"][1]["level"] = json!(2),
			Code::UnknownReference,
			Some("outputs[1].level"),
		),
		(
			"a level that nothing publishes",
			|r| {
				r["outputs"][1]["level"] = json!(0);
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
			"two files of one name",
			|r| r["outputs"][1]["file"] = json!("beach_stone.glb"),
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

	// The budget is counted from the lattice, with the largest count that fits.
	let mut wide = stone.clone();
	wide["steps"][0]["profile"]["levels"][0]["segments"] = json!(36);
	let failure = refused(&wide);
	assert_eq!(failure.detail().measured, Some(json!(1584)));
	assert!(
		failure.detail().next.contains("to 35 or fewer"),
		"{failure}"
	);

	let mut ramp = parsed(WALL);
	ramp["steps"][1]["source"]["height"] = json!(64);
	assert_eq!(refused(&ramp).detail().field.as_deref(), Some("steps[1]"));
	let mut order = parsed(WALL);
	order["steps"].as_array_mut().expect("steps").swap(1, 2);
	assert_eq!(refused(&order).detail().code, Code::UnknownReference);
}

#[test]
fn inputs_are_read_only_under_their_lock() -> Result<()> {
	let bench = Bench::new()?.with_pigment()?;
	let recipe = bench.recipe(&parsed(STONE))?;
	let estimate = evaluate::check(&recipe)?;
	assert_eq!(estimate["meshes"][0]["triangles"], 1496);
	assert_eq!(estimate["textures"][2]["width"], 256);

	let pigment = bench.root.path().join(PIGMENT_FILES[0]);
	let mut pixels = fs::read(&pigment)?;
	pixels[0] ^= 1;
	fs::write(&pigment, &pixels)?;
	let failure = evaluate::check(&recipe).expect_err("a changed input");
	assert_eq!(failure.detail().code, Code::InvalidInput);
	assert_eq!(
		failure.detail().field.as_deref(),
		Some("inputs.pigmentColour.sha256")
	);
	assert_eq!(failure.detail().measured, Some(json!(sha256(&pixels))));

	let mut lock = parsed(STONE_LOCK);
	lock["inputs"]["pigmentColour"]["file"] = json!("../recipe.json");
	fs::write(bench.root.path().join("inputs.lock.json"), lock.to_string())?;
	let failure = evaluate::check(&recipe).expect_err("a path out of the folder");
	assert!(
		failure
			.detail()
			.message
			.contains("leaves the recipe's folder"),
		"{failure}"
	);

	let mut unlisted = parsed(STONE);
	unlisted["steps"][1]["source"]["name"] = json!("moss");
	fs::write(bench.root.path().join("inputs.lock.json"), STONE_LOCK)?;
	pixels[0] ^= 1;
	fs::write(&pigment, &pixels)?;
	let failure = evaluate::check(&bench.recipe(&unlisted)?).expect_err("an input not locked");
	assert_eq!(failure.detail().code, Code::UnknownReference);
	assert_eq!(
		failure.detail().allowed,
		Some(json!(["pigmentColour", "pigmentNormal"]))
	);
	Ok(())
}

#[test]
fn store_drops_what_was_used_longest_ago() -> Result<()> {
	let root = tempfile::tempdir()?;
	let mut store = Store::create(root.path())?;
	store.cache_bytes = 250;
	let day = std::time::Duration::from_hours(24);

	for (age, key) in [(3, "oldest"), (2, "middle"), (1, "newest")] {
		store.cache("mesh", key, &[0; 100])?;
		let path = root.path().join("cache").join(format!("mesh-{key}"));
		let used = std::time::SystemTime::now() - day * age;
		fs::File::options()
			.write(true)
			.open(path)?
			.set_modified(used)?;
	}

	// Reading is use, so the oldest entry becomes the newest.
	assert!(store.cached("mesh", "oldest")?.is_some());
	store.sweep()?;
	assert!(store.cached("mesh", "middle")?.is_none());
	assert!(store.cached("mesh", "oldest")?.is_some());
	assert!(store.cached("mesh", "newest")?.is_some());
	Ok(())
}

#[test]
fn damaged_cache_entry_is_reported_and_never_published() -> Result<()> {
	let bench = Bench::new()?;
	let mut recipe = untextured(WALL);
	bench.run(&recipe)?;
	let before = published(&bench.store())?;

	for path in files(&bench.store().join("cache"))?.into_keys() {
		fs::write(path, b"LKMB")?;
	}

	recipe["steps"][1]["roughness"] = json!(0.5);
	let failure = bench.run(&recipe).expect_err("a truncated cache entry");
	assert_eq!(failure.detail().code, Code::InvalidStore);
	assert!(failure.detail().next.contains("remove"), "{failure}");
	assert_eq!(published(&bench.store())?, before);
	Ok(())
}

// The recipe modules stay general: an asset is named by a recipe, never by them.
#[test]
fn recipe_modules_name_no_asset() {
	for (module, source) in [
		("bench", include_str!("bench.rs")),
		("cli", include_str!("cli.rs")),
		("describe", include_str!("describe.rs")),
		("evaluate", include_str!("evaluate.rs")),
		("failure", include_str!("failure.rs")),
		("package", include_str!("package.rs")),
		("query", include_str!("query.rs")),
		("recipe", include_str!("recipe.rs")),
		("revolve", include_str!("revolve.rs")),
		("store", include_str!("store.rs")),
	] {
		let text = source.to_lowercase();

		for word in ["stone", "wall", "pebble", "house", "beach"] {
			assert!(!text.contains(word), "{module}.rs mentions `{word}`");
		}
	}
}

#[test]
fn described_examples_are_valid_recipes() -> Result<()> {
	let overview = crate::describe::answer(None, &crate::EXAMPLES)?;

	for example in overview["examples"].as_array().context("examples")? {
		Recipe::parse(&example["recipe"].to_string())?;
	}

	assert_eq!(overview["examples"].as_array().map(Vec::len), Some(2));
	assert!(crate::describe::answer(Some("revolve"), &[])?["fields"].is_object());
	assert!(crate::describe::answer(Some("lathe"), &[]).is_err());
	Ok(())
}
