//! The versioned recipe: an ordered list of named steps and the files they publish.
//! Lengths are metres, angles degrees, +Y up. Unknown fields and operations are refused.
use crate::failure::{Code, Failure, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};

pub const VERSION: u32 = 1;
pub const MAX_STEPS: usize = 64;
pub const MAX_LEVELS: usize = 8;
pub const MAX_SEGMENTS: usize = 1024;
pub const MAX_ROWS: usize = 1024;
/// Three corners a triangle, so no split at a seam can overflow 16-bit indices.
pub const MAX_TRIANGLES: usize = u16::MAX as usize / 3;
pub const EXPONENT: [f64; 2] = [0.05, 8.];
pub const MAX_METRES: f64 = 1000.;
pub const MAX_LOBES: usize = 16;
pub const MAX_WAVES: u32 = 64;
const MAX_NAME: usize = 64;
const FIELDS: [&str; 4] = ["version", "inputs", "steps", "outputs"];
const DESCRIBE: &str = "run `describe` for the operations and `describe OPERATION` for its fields";

#[derive(Clone, Debug, PartialEq)]
pub struct Recipe {
	/// A lock file beside the recipe that binds input names to files by digest.
	pub inputs: Option<String>,
	pub steps: Vec<Step>,
	pub outputs: Vec<Output>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Step {
	pub id: String,
	pub op: Op,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Op {
	Revolve(Revolve),
	Texture(Texture),
	Material(Material),
}

/// Rings of points around the up axis, joined row to row into a welded surface.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Revolve {
	pub profile: Profile,
	/// Leave out for a closed ring. An arc leaves both ends open.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub arc_deg: Option<Arc>,
	pub uv: UvRect,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Arc {
	/// Measured from +X towards -Z, so -90 faces +Z.
	pub start: f64,
	pub sweep: f64,
}

/// The part of the texture this surface fills, in fractions of it with v up.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct UvRect {
	pub origin: [f64; 2],
	pub size: [f64; 2],
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(tag = "curve", rename_all = "camelCase")]
pub enum Profile {
	Superellipse(Superellipse),
	Rows(Rows),
}

/// A rounded solid between two poles. An exponent of 1 is an ellipse; below 1 is squarer.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Superellipse {
	/// Exponent on the side outline, pole to pole.
	#[serde(default = "one")]
	pub wear: f64,
	/// Exponent on the outline seen from above.
	#[serde(default = "one")]
	pub shoulder: f64,
	/// Exponent on the height.
	#[serde(default = "one")]
	pub flattening: f64,
	#[serde(default)]
	pub lobes: Vec<Lobe>,
	/// Depth grows by this fraction across the unit width.
	#[serde(default)]
	pub taper: f64,
	/// Height grows by this fraction across the unit depth.
	#[serde(default)]
	pub tilt: f64,
	/// Height added at the corners of the unit outline, with opposite signs on neighbours.
	#[serde(default)]
	pub twist_m: f64,
	/// Half the width along X, the height along Y and the depth along Z.
	pub half_size_m: [f64; 3],
	pub levels: Vec<EvenLevel>,
}

/// Scales the radius by `1 + radius * amplitude * wave(waves * angle + heightPhase * z)`,
/// where `z` runs from -1 at the first pole to 1 at the last.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Lobe {
	pub amplitude: f64,
	pub waves: u32,
	#[serde(default)]
	pub height_phase: f64,
	pub wave: Wave,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Wave {
	Cos,
	Sin,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct EvenLevel {
	pub segments: usize,
	/// Spans from pole to pole, evenly spaced in latitude.
	pub sections: usize,
}

/// Rings given one by one, first row to last. A radius of zero is a pole.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Rows {
	pub levels: Vec<RowLevel>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct RowLevel {
	pub segments: usize,
	pub rows: Vec<Row>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Row {
	pub radius_m: f64,
	pub height_m: f64,
	/// Where this row sits across `uv.size[1]`, from 0 to 1.
	pub v: f64,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Texture {
	pub file: String,
	pub encoding: Encoding,
	pub source: Source,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Encoding {
	/// sRGB colour, averaged in linear light, stored as BC7.
	Colour,
	/// Tangent-space normals, renormalised per mip, stored as BC5.
	Normal,
	/// Plain numbers, stored as BC7.
	Data,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase", deny_unknown_fields)]
pub enum Source {
	/// Pixels from the lock file.
	Input { name: String },
	/// The ramp that the second UV set of every mesh indexes by open sky.
	VisibilityRamp {},
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Material {
	pub name: String,
	pub roughness: f64,
	/// Linear RGB that multiplies the colour texture, or stands in for it.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub colour_factor: Option<[f64; 3]>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub colour: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub normal: Option<String>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub visibility: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Output {
	pub file: String,
	/// The step that makes the surface.
	pub mesh: String,
	#[serde(default)]
	pub level: usize,
	/// The name of the single node in the file.
	pub node: String,
	pub material: String,
	#[serde(default)]
	pub checks: Checks,
}

/// Gates on the reloaded file. A failed check publishes nothing.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Checks {
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub size_mm: Option<SizeCheck>,
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub max_triangles: Option<usize>,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct SizeCheck {
	pub target: [f64; 3],
	pub tolerance: f64,
}

fn one() -> f64 {
	1.
}

fn invalid(message: impl Into<String>, next: &str) -> Failure {
	Failure::new(Code::InvalidRecipe, message, next)
}

impl Revolve {
	pub fn levels(&self) -> usize {
		match &self.profile {
			Profile::Superellipse(shape) => shape.levels.len(),
			Profile::Rows(shape) => shape.levels.len(),
		}
	}
}

impl Recipe {
	/// Reads the text an agent wrote. Every failure names the step and the field.
	pub fn parse(text: &str) -> Result<Self> {
		let value: Value = serde_json::from_str(text).map_err(|error| {
			invalid(
				format!("the recipe is not JSON: {error}"),
				"fix the syntax at that line and column",
			)
		})?;
		let Value::Object(mut root) = value else {
			return Err(invalid(
				"the recipe must be a JSON object",
				"wrap it as {\"version\": 1, \"steps\": [], \"outputs\": []}",
			));
		};

		if root.remove("version") != Some(json!(VERSION)) {
			return Err(Failure::new(
				Code::UnsupportedVersion,
				"this tool reads recipe version 1 only",
				"set \"version\" to 1 and use the fields that `describe` lists",
			)
			.field("version")
			.allowed(VERSION));
		}

		let inputs = match root.remove("inputs") {
			None => None,
			Some(Value::String(path)) => Some(path),
			Some(_) => {
				return Err(invalid(
					"`inputs` must be the path of a lock file",
					"name a lock file beside the recipe, or remove the field",
				)
				.field("inputs"));
			}
		};
		let steps = list(&mut root, "steps")?
			.into_iter()
			.enumerate()
			.map(|(index, value)| Step::parse(index, value))
			.collect::<Result<_>>()?;
		let outputs = list(&mut root, "outputs")?
			.into_iter()
			.enumerate()
			.map(|(index, value)| {
				serde_json::from_value(value).map_err(|error| {
					invalid(format!("output {index}: {error}"), DESCRIBE)
						.field(format!("outputs[{index}]"))
				})
			})
			.collect::<Result<_>>()?;

		if let Some(unknown) = root.keys().next() {
			return Err(invalid(format!("unknown field `{unknown}`"), "remove it")
				.field(unknown.clone())
				.allowed(json!(FIELDS)));
		}

		let recipe = Self {
			inputs,
			steps,
			outputs,
		};
		recipe.validate()?;
		Ok(recipe)
	}

	/// The recipe with every default written out. Revisions and cache keys hash this form,
	/// so spelling out a default changes nothing.
	pub fn to_value(&self) -> Value {
		let steps: Vec<_> = self.steps.iter().map(Step::to_value).collect();
		json!({
			"version": VERSION,
			"inputs": self.inputs,
			"steps": steps,
			"outputs": self.outputs,
		})
	}

	pub fn step(&self, id: &str) -> Option<(usize, &Step)> {
		self.steps
			.iter()
			.enumerate()
			.find(|(_, step)| step.id == id)
	}

	fn validate(&self) -> Result<()> {
		let count = |field: &str, len: usize, limit: usize| {
			if (1..=limit).contains(&len) {
				return Ok(());
			}

			Err(Failure::new(
				Code::LimitExceeded,
				format!("`{field}` holds {len} entries"),
				format!("keep between 1 and {limit}"),
			)
			.field(field)
			.measured(len)
			.allowed(json!([1, limit])))
		};
		count("steps", self.steps.len(), MAX_STEPS)?;
		count("outputs", self.outputs.len(), MAX_STEPS)?;
		let mut files = BTreeSet::new();
		let mut earlier: BTreeMap<&str, &Op> = BTreeMap::new();

		for (index, step) in self.steps.iter().enumerate() {
			let at = At {
				step: &step.id,
				path: format!("steps[{index}]"),
			};
			name(&step.id).map_err(|why| at.refuse("id", &why))?;

			match &step.op {
				Op::Revolve(shape) => shape.validate(&at)?,
				Op::Texture(texture) => {
					file(&texture.file, ".ktx2", &mut files)
						.map_err(|why| at.refuse("file", &why))?;
				}
				Op::Material(material) => material.validate(&at, &earlier)?,
			}

			if earlier.insert(&step.id, &step.op).is_some() {
				return Err(at.refuse("id", "another step already has this id"));
			}
		}

		let mut used = BTreeSet::new();

		for (index, output) in self.outputs.iter().enumerate() {
			let at = At {
				step: &output.mesh,
				path: format!("outputs[{index}]"),
			};
			file(&output.file, ".glb", &mut files).map_err(|why| at.refuse("file", &why))?;
			label(&output.node).map_err(|why| at.refuse("node", &why))?;
			output.validate(&at, &earlier, &mut used)?;
		}

		self.unused(&used)
	}

	// A step or level that nothing publishes is a typo more often than a plan.
	fn unused(&self, used: &BTreeSet<(&str, usize)>) -> Result<()> {
		for (index, step) in self.steps.iter().enumerate() {
			let levels = match &step.op {
				Op::Revolve(shape) => shape.levels(),
				Op::Texture(_) | Op::Material(_) => 1,
			};

			if let Some(level) =
				(0..levels).find(|&level| !used.contains(&(step.id.as_str(), level)))
			{
				return Err(Failure::new(
					Code::UnknownReference,
					format!("nothing uses level {level} of step `{}`", step.id),
					"reference it from an output or a material, or remove it",
				)
				.step(&step.id)
				.field(format!("steps[{index}]")));
			}
		}

		Ok(())
	}
}

fn list(root: &mut Map<String, Value>, field: &str) -> Result<Vec<Value>> {
	match root.remove(field) {
		Some(Value::Array(items)) => Ok(items),
		_ => Err(invalid(
			format!("`{field}` must be an array"),
			"add it as a list of objects",
		)
		.field(field)),
	}
}

impl Step {
	fn parse(index: usize, value: Value) -> Result<Self> {
		let field = format!("steps[{index}]");
		let Value::Object(mut map) = value else {
			return Err(invalid(
				format!("step {index} must be an object"),
				"write it as {\"id\": \"name\", \"op\": \"revolve\"} with that operation's fields",
			)
			.field(field));
		};
		let Some(Value::String(id)) = map.remove("id") else {
			return Err(invalid(
				format!("step {index} has no `id`"),
				"give it a short unique name, such as \"id\": \"body\"",
			)
			.field(format!("{field}.id")));
		};
		let op = serde_json::from_value(Value::Object(map)).map_err(|error| {
			invalid(format!("step `{id}`: {error}"), DESCRIBE)
				.step(&id)
				.field(field)
		})?;
		Ok(Self { id, op })
	}

	fn to_value(&self) -> Value {
		let mut value = serde_json::to_value(&self.op).expect("an operation serialises to JSON");
		value["id"] = json!(self.id);
		value
	}
}

/// The step and path a check speaks about.
struct At<'a> {
	step: &'a str,
	path: String,
}

impl At<'_> {
	fn refuse(&self, field: &str, why: &str) -> Failure {
		invalid(
			format!("`{field}` of step `{}` {why}", self.step),
			"change that value",
		)
		.step(self.step)
		.field(format!("{}.{field}", self.path))
	}

	fn range(&self, field: &str, value: f64, [low, high]: [f64; 2]) -> Result<()> {
		if (low..=high).contains(&value) {
			return Ok(());
		}

		Err(Failure::new(
			Code::LimitExceeded,
			format!("`{field}` of step `{}` is {value}", self.step),
			format!("set it between {low} and {high}"),
		)
		.step(self.step)
		.field(format!("{}.{field}", self.path))
		.measured(value)
		.allowed(json!([low, high])))
	}

	fn count(&self, field: &str, value: usize, [low, high]: [usize; 2]) -> Result<()> {
		self.range(field, value as f64, [low as f64, high as f64])
	}

	fn missing(&self, field: &str, id: &str, wanted: &str) -> Failure {
		Failure::new(
			Code::UnknownReference,
			format!("`{field}` names `{id}`, which is not {wanted}"),
			format!("name {wanted}, or add that step"),
		)
		.step(self.step)
		.field(format!("{}.{field}", self.path))
	}
}

fn name(id: &str) -> std::result::Result<(), String> {
	let plain = id
		.chars()
		.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');

	if plain && id.starts_with(|c: char| c.is_ascii_alphabetic()) && id.len() <= MAX_NAME {
		return Ok(());
	}

	Err(format!(
		"must start with a letter and hold at most {MAX_NAME} letters, digits, `_` or `-`"
	))
}

fn label(text: &str) -> std::result::Result<(), String> {
	if !text.is_empty() && text.len() <= MAX_NAME && !text.chars().any(char::is_control) {
		return Ok(());
	}

	Err(format!("must hold 1 to {MAX_NAME} printable characters"))
}

// One folder receives every file, so a name can neither leave it nor hide in it.
fn file<'a>(
	file: &'a str,
	extension: &str,
	taken: &mut BTreeSet<&'a str>,
) -> std::result::Result<(), String> {
	let stem = file.strip_suffix(extension).unwrap_or_default();
	let plain = stem
		.chars()
		.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');

	if stem.is_empty() || !plain || stem.starts_with('.') || file.len() > MAX_NAME {
		return Err(format!(
			"must be a plain file name ending in `{extension}`, without folders"
		));
	}

	if !taken.insert(file) {
		return Err("repeats the name of another published file".into());
	}

	Ok(())
}

impl Revolve {
	fn validate(&self, at: &At) -> Result<()> {
		if let Some(arc) = self.arc_deg {
			at.range("arcDeg.start", arc.start, [-360., 360.])?;

			if !(arc.sweep > 0. && arc.sweep < 360.) {
				return Err(at.refuse(
					"arcDeg.sweep",
					"must be above 0 and below 360; leave `arcDeg` out for a closed ring",
				));
			}
		}

		for axis in 0..2 {
			at.range(
				&format!("uv.origin[{axis}]"),
				self.uv.origin[axis],
				[0., 1.],
			)?;
			let room = 1. - self.uv.origin[axis];

			if !(self.uv.size[axis] > 0. && self.uv.size[axis] <= room) {
				return Err(at.refuse(
					&format!("uv.size[{axis}]"),
					&format!(
						"must be above 0 and at most {room}, so the rectangle stays in the texture"
					),
				));
			}
		}

		at.count("profile.levels", self.levels(), [1, MAX_LEVELS])?;

		match &self.profile {
			Profile::Superellipse(shape) => shape.validate(at)?,
			Profile::Rows(shape) => shape.validate(at)?,
		}

		let least = if self.arc_deg.is_some() { 1 } else { 3 };

		for level in 0..self.levels() {
			let grid = crate::revolve::Grid::of(self, level);
			let path = format!("profile.levels[{level}]");
			at.count(
				&format!("{path}.segments"),
				grid.segments,
				[least, MAX_SEGMENTS],
			)?;
			let triangles = grid.triangles();

			if triangles > MAX_TRIANGLES {
				let fit = MAX_TRIANGLES / (triangles / grid.segments);
				return Err(Failure::new(
					Code::LimitExceeded,
					format!(
						"level {level} of step `{}` has {triangles} triangles",
						at.step
					),
					format!("set `{path}.segments` to {fit} or fewer, or use fewer rows"),
				)
				.step(at.step)
				.field(format!("{}.{path}", at.path))
				.measured(triangles)
				.allowed(json!([1, MAX_TRIANGLES])));
			}
		}

		Ok(())
	}
}

impl Superellipse {
	fn validate(&self, at: &At) -> Result<()> {
		for (field, exponent) in [
			("wear", self.wear),
			("shoulder", self.shoulder),
			("flattening", self.flattening),
		] {
			at.range(&format!("profile.{field}"), exponent, EXPONENT)?;
		}

		for (field, value) in [
			("taper", self.taper),
			("tilt", self.tilt),
			("twistM", self.twist_m),
		] {
			at.range(&format!("profile.{field}"), value, [-1., 1.])?;
		}

		for (axis, half) in self.half_size_m.into_iter().enumerate() {
			if !(half > 0. && half <= MAX_METRES) {
				return Err(at.refuse(
					&format!("profile.halfSizeM[{axis}]"),
					&format!("must be above 0 and at most {MAX_METRES} metres"),
				));
			}
		}

		if self.lobes.len() > MAX_LOBES {
			at.count("profile.lobes", self.lobes.len(), [0, MAX_LOBES])?;
		}

		for (index, lobe) in self.lobes.iter().enumerate() {
			let path = format!("profile.lobes[{index}]");
			at.range(&format!("{path}.amplitude"), lobe.amplitude, [-1., 1.])?;
			at.range(
				&format!("{path}.heightPhase"),
				lobe.height_phase,
				[-64., 64.],
			)?;
			at.count(
				&format!("{path}.waves"),
				lobe.waves as usize,
				[1, MAX_WAVES as usize],
			)?;
		}

		for (index, level) in self.levels.iter().enumerate() {
			let field = format!("profile.levels[{index}].sections");
			at.count(&field, level.sections, [2, MAX_ROWS])?;
		}

		Ok(())
	}
}

impl Rows {
	fn validate(&self, at: &At) -> Result<()> {
		for (index, level) in self.levels.iter().enumerate() {
			let path = format!("profile.levels[{index}].rows");
			at.count(&path, level.rows.len(), [2, MAX_ROWS])?;
			let last = level.rows.len() - 1;

			for (row, ring) in level.rows.iter().enumerate() {
				at.range(
					&format!("{path}[{row}].radiusM"),
					ring.radius_m,
					[0., MAX_METRES],
				)?;
				let height = [-MAX_METRES, MAX_METRES];
				at.range(&format!("{path}[{row}].heightM"), ring.height_m, height)?;
				at.range(&format!("{path}[{row}].v"), ring.v, [0., 1.])?;

				if ring.radius_m == 0. && row != 0 && row != last {
					return Err(at.refuse(
						&format!("{path}[{row}].radiusM"),
						"is zero between two rings; only the first or last row can close to a pole",
					));
				}

				let same = |other: &Row| {
					other.radius_m == ring.radius_m && other.height_m == ring.height_m
				};

				if row != 0 && same(&level.rows[row - 1]) {
					return Err(at.refuse(
						&format!("{path}[{row}]"),
						"repeats the row before it, which leaves faces without area",
					));
				}
			}
		}

		Ok(())
	}
}

impl Material {
	fn validate(&self, at: &At, earlier: &BTreeMap<&str, &Op>) -> Result<()> {
		label(&self.name).map_err(|why| at.refuse("name", &why))?;
		at.range("roughness", self.roughness, [0., 1.])?;

		for (axis, channel) in self.colour_factor.into_iter().flatten().enumerate() {
			at.range(&format!("colourFactor[{axis}]"), channel, [0., 1.])?;
		}

		for (field, id, wanted) in [
			("colour", &self.colour, Encoding::Colour),
			("normal", &self.normal, Encoding::Normal),
			("visibility", &self.visibility, Encoding::Data),
		] {
			let Some(id) = id else { continue };
			let found = earlier.get(id.as_str());

			if !matches!(found, Some(Op::Texture(texture)) if texture.encoding == wanted) {
				let encoding = json!(wanted);
				let wanted = format!("an earlier texture step with encoding {encoding}");
				return Err(at.missing(field, id, &wanted));
			}
		}

		Ok(())
	}

	pub fn textures(&self) -> impl Iterator<Item = &str> {
		[&self.colour, &self.normal, &self.visibility]
			.into_iter()
			.flatten()
			.map(String::as_str)
	}
}

impl Output {
	fn validate<'a>(
		&'a self,
		at: &At,
		steps: &BTreeMap<&str, &'a Op>,
		used: &mut BTreeSet<(&'a str, usize)>,
	) -> Result<()> {
		let Some(Op::Revolve(shape)) = steps.get(self.mesh.as_str()) else {
			return Err(at.missing("mesh", &self.mesh, "a step that makes a surface"));
		};

		if self.level >= shape.levels() {
			let last = shape.levels() - 1;
			return Err(at
				.missing("level", &self.level.to_string(), "a level of that step")
				.measured(self.level)
				.allowed(json!([0, last])));
		}

		let Some(Op::Material(material)) = steps.get(self.material.as_str()) else {
			return Err(at.missing("material", &self.material, "a material step"));
		};
		used.insert((&self.mesh, self.level));
		used.insert((&self.material, 0));
		used.extend(material.textures().map(|id| (id, 0)));

		if let Some(size) = self.checks.size_mm {
			at.range(
				"checks.sizeMm.tolerance",
				size.tolerance,
				[0., MAX_METRES * 1000.],
			)?;

			for (axis, target) in size.target.into_iter().enumerate() {
				let field = format!("checks.sizeMm.target[{axis}]");
				at.range(&field, target, [0., MAX_METRES * 1000.])?;
			}
		}

		let Some(limit) = self.checks.max_triangles else {
			return Ok(());
		};
		let grid = crate::revolve::Grid::of(shape, self.level);
		let triangles = grid.triangles();

		if triangles <= limit {
			return Ok(());
		}

		// Counted before anything is built, because the lattice alone decides it.
		let fit = limit / (triangles / grid.segments);
		Err(Failure::new(
			Code::CheckFailed,
			format!(
				"`{}` would hold {triangles} triangles, above its budget of {limit}",
				self.file
			),
			format!(
				"set `segments` of level {} in step `{}` to {fit} or fewer, use fewer rows, or \
				 raise `checks.maxTriangles`",
				self.level, self.mesh
			),
		)
		.step(&self.mesh)
		.field(format!("{}.checks.maxTriangles", at.path))
		.measured(triangles)
		.allowed(json!([0, limit])))
	}
}
