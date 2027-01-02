//! Questions about a published revision, answered as numbers. A revision never
//! changes, so the same question about the same revision has the same answer.
use crate::{
	evaluate::{Part, Revision},
	failure::{Code, Failure, Result},
	package::{self, Surface},
	picture::{self, Subject},
	session::Session,
	store::Store,
};
use glam::Vec3;
use serde_json::{Map, Value, json};
use std::{
	collections::{BTreeMap, BTreeSet},
	path::PathBuf,
};

const MM: f64 = 1000.;
const AXES: [&str; 3] = ["x", "y", "z"];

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
	/// A picture of a part from a camera file.
	Picture(Shot),
	/// The pixels a part covers from a camera file.
	Silhouette(Shot),
	/// How a part's picture differs from the one of an earlier revision.
	Difference {
		shot: Shot,
		from: Option<String>,
		threshold: u8,
	},
	/// Pictures from eyes in a circle about the camera's target.
	Turntable { shot: Shot, views: usize },
}

/// What a picture question names beside the revision.
pub struct Shot {
	pub part: String,
	pub camera: PathBuf,
	pub clay: bool,
}

/// Pictures are drawn in `session`, which may have seen other questions before.
pub fn answer(
	store: &Store,
	revision: Option<&str>,
	query: &Query,
	session: &mut Session,
) -> Result<Value> {
	if matches!(query, Query::Status) {
		// The folder has one status. Taking a revision and ignoring it would answer a
		// question that was not asked.
		if revision.is_some() {
			return Err(Failure::new(
				Code::Usage,
				"`--revision` does not apply to `status`, which is about the folder",
				"leave `--revision` out, or ask `summary --revision REVISION` about one revision",
			));
		}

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
			"inputs": record.inputs,
			"tool": record.tool,
			"codec": record.codec,
			"solves": record.solves,
		})),
		Query::Measure { part } => {
			let parts = select(&record, part)?;
			Ok(json!({"revision": record.id, "parts": parts}))
		}
		Query::Budget => Ok(budget(&record)),
		Query::Changes { from } => {
			let from = earlier(store, &id, from.as_deref())?;
			Ok(changes(&store.record(&from)?, &record))
		}
		Query::Section { part, axis, at_mm } => {
			let cuts: Vec<_> = select(&record, part)?
				.into_iter()
				.map(|part| section(store, &record, part, *axis, *at_mm))
				.collect::<Result<_>>()?;
			Ok(json!({"revision": record.id, "sections": cuts}))
		}
		Query::Picture(shot) => picture::picture(&subject(store, &record, shot), session),
		Query::Silhouette(shot) => picture::silhouette(&subject(store, &record, shot), session),
		Query::Difference {
			shot,
			from,
			threshold,
		} => {
			let from = earlier(store, &id, from.as_deref())?;
			let before: Revision = store.record(&from)?;
			picture::difference(&subject(store, &record, shot), &before, *threshold, session)
		}
		Query::Turntable { shot, views } => {
			picture::turntable(&subject(store, &record, shot), *views, session)
		}
	}
}

fn subject<'a>(store: &'a Store, record: &'a Revision, shot: &'a Shot) -> Subject<'a> {
	Subject {
		store,
		record,
		part: &shot.part,
		camera: &shot.camera,
		clay: shot.clay,
	}
}

// What to compare `to` with. Only `head` remembers what it replaced, so any other
// revision has to be told its counterpart.
fn earlier(store: &Store, to: &str, from: Option<&str>) -> Result<String> {
	if let Some(wanted) = from {
		return store.resolve(Some(wanted));
	}

	let head = store.head()?.filter(|head| head.revision == to);
	let asked = if head.is_some() {
		"there is no earlier evaluation to compare with"
	} else {
		"only the current revision knows what it replaced"
	};
	head.and_then(|head| head.previous).ok_or_else(|| {
		Failure::new(
			Code::UnknownRevision,
			asked,
			"name the revision to compare with: `--from REVISION`",
		)
		.allowed(store.known().unwrap_or_default())
	})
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

// Every scalar of a document by its JSON pointer, so two documents compare field by field.
fn leaves(path: &str, value: &Value, found: &mut BTreeMap<String, Value>) {
	match value {
		Value::Object(map) if !map.is_empty() => {
			for (key, child) in map {
				let key = key.replace('~', "~0").replace('/', "~1");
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

// A list of named things as an object under those names, and the names in order. An
// edit then keeps its path when a step is added in front of it or moved.
fn named(list: &Value, name: &str) -> (Value, Value) {
	let mut by_name = Map::new();
	let mut order = Vec::new();

	for item in list.as_array().into_iter().flatten() {
		let mut rest = item.clone();
		let key = rest.as_object_mut().and_then(|fields| fields.remove(name));
		let key = key.as_ref().and_then(Value::as_str).unwrap_or_default();
		order.push(key.to_owned());
		by_name.insert(key.to_owned(), rest);
	}

	(Value::Object(by_name), json!(order))
}

// Everything that decides a revision, under paths that an agent can find again: steps
// by their `id`, outputs by their `file`, locked files by their name.
fn decided(record: &Revision) -> BTreeMap<String, Value> {
	let (steps, step_order) = named(&record.recipe["steps"], "id");
	let (outputs, output_order) = named(&record.recipe["outputs"], "file");
	let document = json!({
		"version": record.recipe["version"],
		"inputs": record.recipe["inputs"],
		"steps": steps,
		"outputs": outputs,
		"locked": record.inputs,
		"codec": record.codec,
		"tool": record.tool,
	});
	let mut found = BTreeMap::new();
	leaves("", &document, &mut found);
	// The order is a value of its own. Kept whole, it shows as one edit.
	found.insert("/steps".into(), step_order);
	found.insert("/outputs".into(), output_order);
	found
}

fn changes(from: &Revision, to: &Revision) -> Value {
	let (before, after) = (decided(from), decided(to));
	let paths: BTreeSet<_> = before.keys().chain(after.keys()).collect();
	let edits: Vec<_> = paths
		.into_iter()
		.filter(|path| before.get(*path) != after.get(*path))
		.map(|path| json!({"path": path, "from": before.get(path), "to": after.get(path)}))
		.collect();

	// Sorted into what appeared, what changed, what stayed and what went.
	let sorted = |old: &BTreeMap<&String, &String>, new: &BTreeMap<&String, &String>| {
		let names: BTreeSet<_> = old.keys().chain(new.keys()).copied().collect();
		let mut lists: [Vec<&String>; 4] = Default::default();

		for name in names {
			let list = match (old.get(name), new.get(name)) {
				(None, _) => 0,
				(_, None) => 3,
				(old, new) if old == new => 2,
				_ => 1,
			};
			lists[list].push(name);
		}

		let [added, changed, kept, removed] = lists;
		json!({"added": added, "changed": changed, "kept": kept, "removed": removed})
	};
	fn results(record: &Revision) -> BTreeMap<&String, &String> {
		record.results.iter().collect()
	}

	fn files(record: &Revision) -> BTreeMap<&String, &String> {
		let parts = record.outputs.iter().map(|p| (&p.file, &p.sha256));
		let textures = record.textures.iter().map(|t| (&t.file, &t.sha256));
		parts.chain(textures).collect()
	}

	let measures: Vec<_> = to
		.outputs
		.iter()
		.filter_map(|new| {
			let old = from.outputs.iter().find(|old| old.file == new.file)?;
			let (before, after) = (json!(old.measured), json!(new.measured));
			let mut moved = Map::new();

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
		"results": sorted(&results(from), &results(to)),
		"files": sorted(&files(from), &files(to)),
		"measures": measures,
	})
}

// Cut each edge from its lower-sorted end, so that the two triangles sharing an
// edge compute the very same point and the outline closes without a tolerance.
fn crossing(a: Vec3, b: Vec3, axis: usize, at: f32) -> [u32; 3] {
	let key = |p: Vec3| p.to_array().map(f32::to_bits);
	let (a, b) = if key(a) <= key(b) { (a, b) } else { (b, a) };
	// An end on the plane is the crossing itself. Walking to it along the edge can miss
	// it by a rounding, and a corner that touches the plane would then count as a cut.
	let mut point = if a[axis] == at {
		a
	} else if b[axis] == at {
		b
	} else {
		a + (b - a) * ((at - a[axis]) / (b[axis] - a[axis]))
	};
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
	store.verify(&record.id, &part.file, &part.sha256)?;
	let folder = store.folder(&record.id);
	let beside = |name: &str| package::beside(&folder, name);
	let loaded = package::reload(&folder, &part.file, &part.node, &surface, beside)?;
	let at = (at_mm / MM) as f32;
	let [low, high] = [0, 1].map(|end| part.measured.bounds_m[end][axis]);
	// A point on the plane has to count as one side of it. It counts as above, except
	// on the lowest plane that touches the part, where nothing would be below.
	let above = |corner: Vec3| {
		if at <= low {
			corner[axis] > at
		} else {
			corner[axis] >= at
		}
	};
	let mut ends: BTreeMap<[u32; 3], usize> = BTreeMap::new();
	let mut length = 0.;
	let mut segments = 0;
	let others = [(axis + 1) % 3, (axis + 2) % 3];
	let mut extent = [[f32::INFINITY, f32::NEG_INFINITY]; 2];

	for triangle in &loaded.triangles {
		let side = triangle.map(above);
		let cut: Vec<_> = (0..3)
			.filter(|&edge| side[edge] != side[(edge + 1) % 3])
			.map(|edge| crossing(triangle[edge], triangle[(edge + 1) % 3], axis, at))
			.collect();

		let [first, second] = cut.as_slice() else {
			continue;
		};
		let points = [first, second].map(|bits| Vec3::from_array(bits.map(f32::from_bits)));

		for point in points {
			for (range, other) in extent.iter_mut().zip(others) {
				*range = [range[0].min(point[other]), range[1].max(point[other])];
			}
		}

		// A triangle that touches the plane with one corner cuts it in a point: part of
		// where the outline lies, and no segment of it.
		if first == second {
			continue;
		}

		length += f64::from((points[1] - points[0]).length());
		segments += 1;

		for bits in [first, second] {
			*ends.entry(*bits).or_default() += 1;
		}
	}

	let mut answer = json!({
		"file": part.file,
		"node": part.node,
		"level": part.level,
		"axis": AXES[axis],
		"atMm": at_mm,
		"segments": segments,
		"lengthMm": length * MM,
		"openEnds": ends.values().filter(|&&uses| uses % 2 == 1).count(),
	});

	// A plane through a pole touches the part in one point: an outline without length.
	if extent[0][0] > extent[0][1] {
		return Err(Failure::new(
			Code::LimitExceeded,
			format!(
				"the plane {} = {at_mm} mm does not cut `{}`",
				AXES[axis], part.file
			),
			"choose `--at-mm` inside the allowed range, both ends included",
		)
		.field("at-mm")
		.measured(at_mm)
		.allowed(json!([f64::from(low) * MM, f64::from(high) * MM])));
	}

	for (range, other) in extent.into_iter().zip(others) {
		answer[format!("{}Mm", AXES[other])] = json!(range.map(|m| f64::from(m) * MM));
	}

	Ok(answer)
}
