//! Questions about a published revision, answered as numbers. A revision never
//! changes, so the same question about the same revision has the same answer.
use crate::{
	evaluate::{Part, Revision},
	failure::{Code, Failure, Result},
	package::{self, Surface},
	store::Store,
};
use glam::Vec3;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const MM: f64 = 1000.;

pub enum Query {
	/// The current revision and how the last evaluation ended.
	Status,
	/// Every named part and file of a revision.
	Summary,
	/// Sizes and counts of the parts with this node or file name.
	Measure { part: String },
	/// Every check and byte count, with what was allowed.
	Budget,
	/// What differs from an earlier revision: edits, changed results, files, sizes.
	Changes { from: Option<String> },
	/// The outline where a plane cuts a part.
	Section {
		part: String,
		axis: usize,
		at_mm: f64,
	},
}

pub fn answer(store: &Store, revision: Option<&str>, query: &Query) -> Result<Value> {
	if matches!(query, Query::Status) {
		return Ok(json!({"head": store.head()?, "lastRun": store.last_run()?}));
	}

	let id = store.resolve(revision)?;
	let record: Revision = store.record(&id)?;

	match query {
		Query::Status => unreachable!("answered above"),
		Query::Summary => Ok(json!({
			"revision": record.id,
			"folder": store.folder(&id),
			"parts": record.outputs.iter().map(Part::brief).collect::<Vec<_>>(),
			"textures": record.textures,
			"results": record.results.keys().collect::<Vec<_>>(),
		})),
		Query::Measure { part } => {
			let parts = select(&record, part)?;
			Ok(json!({"revision": record.id, "parts": parts}))
		}
		Query::Budget => Ok(budget(&record)),
		Query::Changes { from } => {
			let from = match from {
				Some(wanted) => store.resolve(Some(wanted))?,
				None => store
					.head()?
					.and_then(|head| head.previous)
					.ok_or_else(|| {
						Failure::new(
							Code::UnknownRevision,
							"there is no earlier evaluation to compare with",
							"edit the recipe and run it again, or name one with `--from REVISION`",
						)
					})?,
			};
			Ok(changes(&store.record(&from)?, &record))
		}
		Query::Section { part, axis, at_mm } => {
			let cuts: Vec<_> = select(&record, part)?
				.into_iter()
				.map(|part| section(store, &record, part, *axis, *at_mm))
				.collect::<Result<_>>()?;
			Ok(json!({"revision": record.id, "sections": cuts}))
		}
	}
}

fn select<'a>(record: &'a Revision, wanted: &str) -> Result<Vec<&'a Part>> {
	let parts: Vec<_> = record
		.outputs
		.iter()
		.filter(|part| part.node == wanted || part.file == wanted)
		.collect();

	if !parts.is_empty() {
		return Ok(parts);
	}

	let known: BTreeSet<_> = record
		.outputs
		.iter()
		.flat_map(|part| [&part.node, &part.file])
		.collect();
	Err(Failure::new(
		Code::UnknownPart,
		format!("no part is named `{wanted}`"),
		"name a node or a file from the allowed",
	)
	.allowed(json!(known)))
}

fn budget(record: &Revision) -> Value {
	let parts: Vec<_> = record
		.outputs
		.iter()
		.map(|part| {
			json!({
				"file": part.file,
				"node": part.node,
				"level": part.level,
				"triangles": part.measured.triangles,
				"vertices": part.measured.vertices,
				"primitives": 1,
				"bytes": part.bytes,
				"checks": part.checks,
			})
		})
		.collect();
	let textures: Vec<_> = record
		.textures
		.iter()
		.map(|t| json!({"file": t.file, "bytes": t.bytes, "width": t.width, "height": t.height}))
		.collect();
	let bytes = record.outputs.iter().map(|part| part.bytes).sum::<usize>()
		+ record.textures.iter().map(|t| t.bytes).sum::<usize>();
	let ok = record
		.outputs
		.iter()
		.flat_map(|part| &part.checks)
		.all(|check| check.ok);
	json!({
		"revision": record.id, "withinBudget": ok, "parts": parts, "textures": textures,
		"totalBytes": bytes
	})
}

// Every scalar of a document by its JSON pointer, so two recipes compare field by field.
fn leaves(path: &str, value: &Value, found: &mut BTreeMap<String, Value>) {
	match value {
		Value::Object(map) if !map.is_empty() => {
			for (key, child) in map {
				leaves(&format!("{path}/{key}"), child, found);
			}
		}
		Value::Array(items) if !items.is_empty() => {
			for (index, child) in items.iter().enumerate() {
				leaves(&format!("{path}/{index}"), child, found);
			}
		}
		scalar => {
			found.insert(path.to_owned(), scalar.clone());
		}
	}
}

fn changes(from: &Revision, to: &Revision) -> Value {
	let (mut before, mut after) = (BTreeMap::new(), BTreeMap::new());
	leaves("", &from.recipe, &mut before);
	leaves("", &to.recipe, &mut after);
	let paths: BTreeSet<_> = before.keys().chain(after.keys()).collect();
	let edits: Vec<_> = paths
		.into_iter()
		.filter(|path| before.get(*path) != after.get(*path))
		.map(|path| json!({"path": path, "from": before.get(path), "to": after.get(path)}))
		.collect();

	let names: BTreeSet<_> = from.results.keys().chain(to.results.keys()).collect();
	let (mut changed, mut kept, mut removed) = (Vec::new(), Vec::new(), Vec::new());

	for name in names {
		match (from.results.get(name), to.results.get(name)) {
			(_, None) => removed.push(name),
			(old, new) if old == new => kept.push(name),
			_ => changed.push(name),
		}
	}

	let digests = |record: &Revision| -> BTreeMap<String, String> {
		let parts = record
			.outputs
			.iter()
			.map(|p| (p.file.clone(), p.sha256.clone()));
		let textures = record
			.textures
			.iter()
			.map(|t| (t.file.clone(), t.sha256.clone()));
		parts.chain(textures).collect()
	};
	let (old_files, new_files) = (digests(from), digests(to));
	let files: Vec<_> = new_files
		.iter()
		.filter(|(file, digest)| old_files.get(*file) != Some(digest))
		.map(|(file, _)| file)
		.collect();
	let measures: Vec<_> = to
		.outputs
		.iter()
		.filter_map(|new| {
			let old = from.outputs.iter().find(|old| old.file == new.file)?;
			let (before, after) = (json!(old.measured), json!(new.measured));
			let mut moved = serde_json::Map::new();

			// Only what moved, each as the value before and the value now.
			for (name, value) in after.as_object()? {
				if before[name] != *value {
					moved.insert(name.clone(), json!([before[name], value]));
				}
			}

			if moved.is_empty() {
				return None;
			}

			moved.insert("file".into(), json!(new.file));
			Some(Value::Object(moved))
		})
		.collect();
	json!({
		"from": from.id,
		"to": to.id,
		"edits": edits,
		"changed": changed,
		"kept": kept,
		"removed": removed,
		"changedFiles": files,
		"measures": measures,
	})
}

// Cut each edge from its lower-sorted end, so that the two triangles sharing an
// edge compute the very same point and the outline closes without a tolerance.
fn crossing(a: Vec3, b: Vec3, axis: usize, at: f32) -> [u32; 3] {
	let key = |p: Vec3| p.to_array().map(f32::to_bits);
	let (a, b) = if key(a) <= key(b) { (a, b) } else { (b, a) };
	let t = (at - a[axis]) / (b[axis] - a[axis]);
	let mut point = a + (b - a) * t;
	point[axis] = at;
	point.to_array().map(|x| (x + 0.).to_bits())
}

fn section(
	store: &Store,
	record: &Revision,
	part: &Part,
	axis: usize,
	at_mm: f64,
) -> Result<Value> {
	let material = record.recipe["steps"]
		.as_array()
		.into_iter()
		.flatten()
		.find(|step| step["id"] == json!(part.material));
	let name = material
		.and_then(|step| step["name"].as_str())
		.unwrap_or_default();
	let surface = Surface {
		name,
		roughness: 0.,
		colour_factor: None,
		colour: None,
		normal: None,
		visibility: None,
	};
	let folder = store.folder(&record.id);
	let loaded = package::reload(&folder, &part.file, &part.node, &surface)?;
	let at = (at_mm / MM) as f32;
	let mut ends: BTreeMap<[u32; 3], usize> = BTreeMap::new();
	let mut length = 0.;
	let mut segments = 0;
	let others = [(axis + 1) % 3, (axis + 2) % 3];
	let mut extent = [[f32::INFINITY, f32::NEG_INFINITY]; 2];

	for triangle in &loaded.triangles {
		let above = triangle.map(|corner| corner[axis] >= at);
		let cut: Vec<_> = (0..3)
			.filter(|&side| above[side] != above[(side + 1) % 3])
			.map(|side| crossing(triangle[side], triangle[(side + 1) % 3], axis, at))
			.collect();
		let [first, second] = cut.as_slice() else {
			continue;
		};
		let points = [first, second].map(|bits| Vec3::from_array(bits.map(f32::from_bits)));
		length += f64::from((points[1] - points[0]).length());
		segments += 1;

		for (point, bits) in points.into_iter().zip([first, second]) {
			*ends.entry(*bits).or_default() += 1;

			for (range, other) in extent.iter_mut().zip(others) {
				*range = [range[0].min(point[other]), range[1].max(point[other])];
			}
		}
	}

	let names = ["x", "y", "z"];
	let mut answer = json!({
		"file": part.file,
		"node": part.node,
		"level": part.level,
		"axis": names[axis],
		"atMm": at_mm,
		"segments": segments,
		"lengthMm": length * MM,
		"openEnds": ends.values().filter(|&&uses| uses % 2 == 1).count(),
	});

	if segments == 0 {
		let [low, high] = [0, 1].map(|end| f64::from(part.measured.bounds_m[end][axis]) * MM);
		return Err(Failure::new(
			Code::UnknownPart,
			format!(
				"the plane {} = {at_mm} mm misses `{}`",
				names[axis], part.file
			),
			"choose `--at-mm` inside the allowed range",
		)
		.measured(at_mm)
		.allowed(json!([low, high])));
	}

	for (range, other) in extent.into_iter().zip(others) {
		answer[format!("{}Mm", names[other])] = json!(range.map(|m| f64::from(m) * MM));
	}

	Ok(answer)
}
