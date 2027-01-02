//! A recipe that fits and warps, from its files to what a store publishes. The ones that
//! draw need a GPU or a software Vulkan adapter, and are ignored without
//! `--include-ignored`.
use crate::{
	basis::{Basis, Parts},
	digest::sha256,
	failure::{Code, Failure},
	kernel::Corner,
	query::{Query, Shot},
	recipe_tests::{Bench, files, parsed, published},
	repro::PORTRAIT_RECIPE,
	sitter::{BASIS_FILE, FULL, SMALL, Sitter, TRACES_FILE},
	trace::{Traces, View},
};
use anyhow::{Context, Result, ensure};
use glam::Vec3;
use serde_json::{Value, json};
use std::{fs, sync::LazyLock};

const LOCK: &str = include_str!("../../recipes/clay_portrait/inputs.lock.json");
const RAKING: &str = include_str!("../../recipes/clay_portrait/raking.camera.json");
const MODEL: &str = "portrait.glb";

/// The files of the small sitter, made once for all tests.
static SMALL_FILES: LazyLock<[Vec<u8>; 2]> = LazyLock::new(|| {
	let sitter = Sitter::of(SMALL).expect("a sitter");
	sitter.files().map(|(_, bytes)| bytes)
});

fn lock(basis: &[u8], traces: &[u8]) -> Value {
	let entry = |kind: &str, file: &str, bytes: &[u8]| json!({"kind": kind, "file": file, "sha256": sha256(bytes), "bytes": bytes.len()});
	json!({"version": 1, "inputs": {
		"sitterBasis": entry("basis", BASIS_FILE, basis),
		"sitterTraces": entry("traces", TRACES_FILE, traces),
	}})
}

impl Bench {
	fn holds(&self, basis: &[u8], traces: &[u8]) -> Result<()> {
		let root = self.root.path();
		fs::write(root.join(BASIS_FILE), basis)?;
		fs::write(root.join(TRACES_FILE), traces)?;
		fs::write(
			root.join("inputs.lock.json"),
			lock(basis, traces).to_string(),
		)?;
		Ok(())
	}

	fn with_sitter() -> Result<Self> {
		let bench = Self::new()?;
		let [basis, traces] = &*SMALL_FILES;
		bench.holds(basis, traces)?;
		Ok(bench)
	}
}

fn traces(edit: impl FnOnce(&mut Value)) -> Vec<u8> {
	let mut traces: Value = serde_json::from_slice(&SMALL_FILES[1]).expect("traces are JSON");
	edit(&mut traces);
	traces.to_string().into_bytes()
}

// The same head without its warp.
fn fitted() -> Value {
	let mut recipe = parsed(PORTRAIT_RECIPE);
	recipe["steps"]
		.as_array_mut()
		.expect("steps")
		.retain(|step| step["op"] != "warp");
	recipe["outputs"][0]["nodes"][0]["mesh"] = json!("likeness");
	recipe
}

fn number(value: &Value, path: &str) -> f64 {
	value.pointer(path).and_then(Value::as_f64).expect(path)
}

#[test]
fn the_committed_lock_names_the_files_that_the_tool_writes() -> Result<()> {
	let [(basis_file, basis), (traces_file, traces)] = Sitter::of(FULL)?.files();
	assert_eq!([basis_file, traces_file], [BASIS_FILE, TRACES_FILE]);
	assert_eq!(parsed(LOCK), lock(&basis, &traces));
	Ok(())
}

// What makes a warp cheap to try: an edit of it starts from the fit that is there.
#[test]
fn an_edited_warp_keeps_its_fit() -> Result<()> {
	let bench = Bench::with_sitter()?;
	let mut recipe = parsed(PORTRAIT_RECIPE);
	let first = bench.run(&recipe)?;
	assert_eq!(first["rebuilt"], json!(["likeness", "bust", "bust[0]"]));
	assert_eq!(first["reused"], json!([]));
	let again = bench.run(&recipe)?;
	assert_eq!(again["rebuilt"], json!([]));
	assert_eq!(again["revision"], first["revision"]);
	assert_eq!(again["solves"], first["solves"]);

	recipe["steps"][1]["maxMm"] = json!(1);
	let tighter = bench.run(&recipe)?;
	assert_eq!(tighter["rebuilt"], json!(["bust", "bust[0]"]));
	assert_eq!(tighter["reused"], json!(["likeness"]));
	assert!(number(&tighter, "/solves/0/maxMoveMm") <= 1.);
	assert_ne!(tighter["revision"], first["revision"]);

	// The surface of a warp that the store knows, when only the surface has gone.
	for path in files(&bench.store().join("cache"))?.into_keys() {
		let name = path.file_name().and_then(std::ffi::OsStr::to_str);

		if name.is_some_and(|name| name.starts_with("mesh-")) {
			fs::remove_file(path)?;
		}
	}

	recipe["steps"][1]["maxMm"] = json!(6);
	recipe["steps"][2]["roughness"] = json!(0.5);
	let shaped = bench.run(&recipe)?;
	assert_eq!(shaped["rebuilt"], json!(["bust[0]"]));
	assert_eq!(shaped["reused"], json!(["likeness", "bust"]));

	recipe["steps"][0]["maxSigma"] = json!(2);
	let refitted = bench.run(&recipe)?;
	assert_eq!(refitted["rebuilt"], json!(["likeness", "bust", "bust[0]"]));
	Ok(())
}

#[test]
fn a_record_says_how_near_a_fit_came() -> Result<()> {
	let bench = Bench::with_sitter()?;
	bench.run(&parsed(PORTRAIT_RECIPE))?;
	let summary = bench.ask(&Query::Summary)?;
	let [fit, warp] = ["likeness", "bust"].map(|step| &summary["solves"][step]);
	assert_eq!(fit["amounts"].as_array().map(Vec::len), Some(12));
	assert_eq!(number(warp, "/pinDriftM"), 0.);

	for (solve, marks, iou) in [(fit, 0.5, 0.96), (warp, 0.2, 0.98)] {
		let held = &solve["report"]["heldOut"][0];
		assert!(number(held, "/markErrorPercent/mean") < marks, "{held}");
		assert!(number(held, "/iou") > iou, "{held}");
	}

	let measured = bench.ask(&Query::Measure { part: MODEL.into() })?;
	assert_eq!(measured["openEdges"].as_u64().unwrap_or(0), 0, "{measured}");
	let record = files(&bench.store().join("revisions"))?;
	assert_eq!(record.len(), 2, "a model and its record");
	Ok(())
}

#[test]
fn any_number_of_threads_publishes_the_same_files() -> Result<()> {
	let mut names = Vec::new();

	for threads in [1, 2, 4] {
		let bench = Bench::with_sitter()?;
		let pool = rayon::ThreadPoolBuilder::new()
			.num_threads(threads)
			.build()?;
		let reply = pool.install(|| bench.run(&parsed(PORTRAIT_RECIPE)))?;
		let model = fs::read(
			std::path::Path::new(reply["folder"].as_str().context("a folder")?).join(MODEL),
		)?;
		names.push((reply["revision"].clone(), sha256(&model)));
	}

	assert!(names.iter().all(|name| *name == names[0]), "{names:?}");
	Ok(())
}

// The mistake that a fit would otherwise hide in a face that belongs to nobody.
#[test]
fn swapped_cameras_publish_nothing() -> Result<()> {
	let bench = Bench::with_sitter()?;
	let recipe = parsed(PORTRAIT_RECIPE);
	let first = bench.run(&recipe)?;
	let before = published(&bench.store())?;
	let cameras = traces(|traces| {
		let front = traces["views"][0]["camera"].take();
		let profile = std::mem::replace(&mut traces["views"][2]["camera"], front);
		traces["views"][0]["camera"] = profile;
	});
	let marks = traces(|traces| {
		for field in ["marksPx", "outlinePx"] {
			let front = traces["views"][0][field].take();
			let other = std::mem::replace(&mut traces["views"][1][field], front);
			traces["views"][0][field] = other;
		}
	});

	// The view that misses by more comes first.
	for (swapped, at, pair) in [
		(cameras, 0, json!(["front", "profile"])),
		(marks, 1, json!(["threeQuarter", "front"])),
	] {
		bench.holds(&SMALL_FILES[0], &swapped)?;
		let failure = bench.run(&recipe).expect_err("swapped views");
		let detail = failure.detail();
		println!("{}", serde_json::to_string_pretty(&failure)?);
		assert_eq!(detail.code, Code::SwappedCamera);
		assert_eq!(detail.step.as_deref(), Some("likeness"));
		assert_eq!(
			detail.field.as_deref(),
			Some(format!("inputs.sitterTraces.views[{at}].camera").as_str())
		);
		let measured = detail.measured.as_ref().context("both misses")?;
		assert_eq!(measured["views"], pair);

		// Each of the two is seen better from where the other is said to be.
		for view in 0..2 {
			let [own, other] = ["own", "other"]
				.map(|whose| number(measured, &format!("/{whose}CameraMissPercent/{view}")));
			assert!(other < own / 2., "{measured}");
		}

		assert_eq!(published(&bench.store())?, before);
		let status = bench.ask(&Query::Status)?;
		assert_eq!(status["head"]["revision"], first["revision"]);
		assert_eq!(status["lastRun"]["error"]["code"], "swapped-camera");

		// Nor is there a revision in a store that never had one.
		let fresh = Bench::new()?;
		fresh.holds(&SMALL_FILES[0], &swapped)?;
		fresh.run(&recipe).expect_err("swapped views");
		assert!(!fresh.store().join("head.json").exists());
		assert!(
			!fresh.store().join("revisions").exists()
				|| files(&fresh.store().join("revisions"))?.is_empty()
		);
	}

	bench.holds(&SMALL_FILES[0], &SMALL_FILES[1])?;
	assert_eq!(bench.run(&recipe)?["revision"], first["revision"]);
	Ok(())
}

fn refusal(bench: &Bench, recipe: &Value) -> Result<(Code, String)> {
	let failure: Failure = bench.run(recipe).expect_err("must be refused");
	let detail = failure.detail();
	ensure!(!detail.next.is_empty());
	Ok((detail.code, detail.field.clone().unwrap_or_default()))
}

#[test]
fn recipes_refuse_a_fit_that_its_files_do_not_bear_out() -> Result<()> {
	type Case = (fn(&mut Value), Code, &'static str);
	let bench = Bench::with_sitter()?;
	let cases: [Case; 6] = [
		(
			|recipe| recipe["steps"][0]["mesh"] = json!("sitterTraces"),
			Code::UnknownReference,
			"steps[0].mesh",
		),
		(
			|recipe| recipe["steps"][0]["views"] = json!("nobody"),
			Code::UnknownReference,
			"steps[0].views",
		),
		(
			|recipe| recipe["steps"][0]["weights"] = json!([1, 1]),
			Code::InvalidRecipe,
			"steps[0].weights",
		),
		(
			|recipe| recipe["steps"][0]["maxSigma"] = json!(60),
			Code::LimitExceeded,
			"steps[0].maxSigma",
		),
		(
			|recipe| recipe["steps"][1]["pins"][1] = json!("horns"),
			Code::UnknownReference,
			"steps[1].pins[1]",
		),
		(
			|recipe| recipe["steps"][1]["mesh"] = json!("plasticine"),
			Code::UnknownReference,
			"steps[1].mesh",
		),
	];

	for (edit, code, field) in cases {
		let mut recipe = parsed(PORTRAIT_RECIPE);
		edit(&mut recipe);
		assert_eq!(refusal(&bench, &recipe)?, (code, field.to_owned()));
	}

	assert!(!bench.store().join("head.json").exists());
	Ok(())
}

#[test]
fn files_that_do_not_read_name_the_place() -> Result<()> {
	let bench = Bench::new()?;
	let recipe = parsed(PORTRAIT_RECIPE);
	let [basis, whole] = &*SMALL_FILES;
	let cases = [
		(
			traces(|t| t["views"][1]["marksPx"][4] = json!("left")),
			"inputs.sitterTraces.views[1].marksPx[4]",
		),
		(
			traces(|t| {
				t["views"][2]["marksPx"]
					.as_array_mut()
					.expect("marks")
					.pop();
			}),
			"inputs.sitterTraces.views[2].marksPx",
		),
		(
			traces(|t| t["views"][1]["name"] = json!("front")),
			"inputs.sitterTraces.views[1].name",
		),
		(
			traces(|t| t["version"] = json!(2)),
			"inputs.sitterTraces.version",
		),
	];

	for (traces, field) in cases {
		bench.holds(basis, &traces)?;
		assert_eq!(
			refusal(&bench, &recipe)?,
			(Code::InvalidInput, field.to_owned())
		);
	}

	// A basis cut short, one that is no basis, and one whose header names no such point.
	let cut = &basis[..basis.len() - 4];
	let mut foreign = basis.clone();
	foreign[0] = b'X';

	for broken in [cut, &foreign, b"LKSB"] {
		bench.holds(broken, whole)?;
		let (code, field) = refusal(&bench, &recipe)?;
		assert_eq!(code, Code::InvalidInput);
		assert!(field.starts_with("inputs.sitterBasis"), "{field}");
	}

	// A lock that gives a basis the size of an image, or the wrong length.
	bench.holds(basis, whole)?;
	let path = bench.root.path().join("inputs.lock.json");

	for (key, value) in [
		("width", json!(64)),
		("bytes", json!(7)),
		("bytes", json!(1_u64 << 40)),
	] {
		let mut lock = lock(basis, whole);
		lock["inputs"]["sitterBasis"][key] = value;
		fs::write(&path, lock.to_string())?;
		let (code, field) = refusal(&bench, &recipe)?;
		assert_eq!(code, Code::InvalidInput);
		assert!(field.starts_with("inputs.sitterBasis"), "{field}");
	}

	Ok(())
}

// Each is a whole file that reads as bytes and describes no surface that can be fitted.
#[test]
fn a_basis_is_held_to_what_a_fit_needs() {
	let made = || {
		let points = vec![Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z];
		let corner = |point: usize| Corner {
			point,
			uv: [(point % 2) as f32, (point / 2) as f32],
			tangent: [0.; 4],
		};
		let faces = [[0, 2, 1], [0, 1, 3], [0, 3, 2], [1, 2, 3]];
		Parts {
			modes: vec![vec![Vec3::X * 0.01; 4]],
			points,
			faces: faces.map(|face| face.map(corner)).to_vec(),
			sigma: vec![1.],
			marks: vec![0, 1, 2, 3, 0, 1],
			span: [0, 1],
			regions: [("tip".to_owned(), vec![3])].into(),
		}
	};
	Basis::read(&made().to_bytes()).expect("the one that the others are broken from");
	type Break = (&'static str, fn(&mut Parts));
	let breaks: [Break; 8] = [
		("no number", |parts| parts.points[1].x = f32::NAN),
		("a corner nowhere", |parts| parts.faces[0][1].point = 9),
		("a mark nowhere", |parts| parts.marks[2] = 4),
		("too few marks", |parts| parts.marks.truncate(5)),
		("no span", |parts| parts.span = [0, 6]),
		("a region nowhere", |parts| {
			parts.regions.insert("far".into(), vec![4]);
		}),
		("a spread of zero", |parts| parts.sigma[0] = 0.),
		("a face with no area", |parts| parts.points[2] = Vec3::X),
	];

	for (what, edit) in breaks {
		let mut parts = made();
		edit(&mut parts);
		assert!(Basis::read(&parts.to_bytes()).is_err(), "{what}");
	}
}

// Traces survive being written and read, which the digests of a lock rest on.
#[test]
fn traces_read_back_as_they_were_written() -> Result<()> {
	let sitter = Sitter::of(SMALL)?;
	let read = Traces::read(&SMALL_FILES[1]).map_err(|fault| anyhow::anyhow!(fault.message))?;
	assert_eq!(read, sitter.traces);
	assert!(
		read.paths()
			.all(|(_, view): (_, &View)| view.marks_px.len() == 81)
	);
	Ok(())
}

/// The luminance of every pixel that the head covers, told from the backdrop at the corner.
fn shades(path: &str) -> Result<Vec<f64>> {
	let mut reader =
		png::Decoder::new(std::io::BufReader::new(fs::File::open(path)?)).read_info()?;
	let mut pixels = vec![0; reader.output_buffer_size()];
	let info = reader.next_frame(&mut pixels)?;
	let step = info.color_type.samples();
	ensure!(step >= 3, "a colour picture");
	let (ground, _) = pixels.split_at(3);
	let ground = ground.to_vec();
	Ok(pixels
		.chunks_exact(step)
		.filter(|pixel| pixel[..3] != ground)
		.map(|pixel| pixel[..3].iter().map(|&part| f64::from(part)).sum::<f64>() / 3.)
		.collect())
}

// Light that grazes a surface shows every dent that a front light hides.
#[test]
#[ignore = "needs a GPU or a software Vulkan adapter"]
fn raking_light_shows_a_smooth_head_before_and_after_its_warp() -> Result<()> {
	let bench = Bench::with_sitter()?;
	let camera = bench.root.path().join("raking.camera.json");
	fs::write(&camera, RAKING)?;
	let mut digests = Vec::new();

	for recipe in [fitted(), parsed(PORTRAIT_RECIPE)] {
		bench.run(&recipe)?;
		let shot = Shot {
			part: MODEL.into(),
			camera: camera.clone(),
			clay: true,
		};
		let drawn = bench.ask(&Query::Picture(shot))?;
		println!("{drawn:#}");
		assert_eq!(drawn["surface"], "clay");
		assert_eq!(drawn["silhouette"]["cutBy"], json!([]));
		let coverage = number(&drawn, "/silhouette/coverage");
		assert!((0.2..0.4).contains(&coverage), "{coverage}");

		let shades = shades(drawn["picture"]["file"].as_str().context("a file")?)?;
		let covered = number(&drawn, "/silhouette/coveredPixels");
		assert!(shades.len() as f64 > 0.95 * covered, "{}", shades.len());
		let share = |test: &dyn Fn(f64) -> bool| {
			shades.iter().filter(|&&shade| test(shade)).count() as f64 / shades.len() as f64
		};
		let [dark, lit] = [share(&|shade| shade < 60.), share(&|shade| shade > 110.)];
		println!("{{\"darkShare\": {dark:.3}, \"litShare\": {lit:.3}}}");
		assert!(dark > 0.1 && lit > 0.3, "light from the side: {dark} {lit}");
		digests.push(drawn["picture"]["rgbaSha256"].clone());
	}

	assert_ne!(digests[0], digests[1], "the warp is seen");
	Ok(())
}
