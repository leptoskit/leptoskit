//! The versioned recipe: an ordered list of named steps and the files they publish.
//! Lengths are metres, angles degrees, +Y up. Unknown fields and operations are refused.
use crate::{
	failure::{Code, Failure, Result},
	revolve::Grid,
	strict::{self, Fault, join},
};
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
/// Named parts in one file. The field is a list so that a file of several parts is a
/// longer list and not another recipe version.
pub const MAX_NODES: usize = 1;
pub const EXPONENT: [f64; 2] = [0.05, 8.];
pub const MAX_METRES: f64 = 1000.;
pub const MAX_LOBES: usize = 16;
pub const MAX_WAVES: u32 = 64;
pub const OPERATIONS: [&str; 5] = ["revolve", "fit", "warp", "texture", "material"];
/// Metres from a camera to what it looks at, when a fit begins.
pub const CAMERA_DISTANCE_M: [f64; 2] = [0.05, 1000.];
/// Standard deviations that a fit may take any mode to.
pub const MAX_SIGMA: [f64; 2] = [0.1, 6.];
pub const ITERATIONS: [usize; 2] = [1, 64];
/// How much one view counts beside another.
pub const VIEW_WEIGHT: [f64; 2] = [0.01, 100.];
/// Millimetres that a warp may move a point.
pub const MAX_MOVE_MM: [f64; 2] = [0.001, 1000.];
/// Millimetres after which a pull has mostly died away.
pub const SPREAD_MM: [f64; 2] = [0.1, 10_000.];
/// Fits and warps of one recipe together.
pub const MAX_SOLVES: usize = 16;
pub const CURVES: [&str; 2] = ["superellipse", "rows"];
pub const SOURCES: [&str; 2] = ["input", "visibilityRamp"];
const MAX_NAME: usize = 64;
/// What the name of a published model ends in.
pub const MODEL_FILE: &str = ".glb";
/// What the name of a published texture ends in.
pub const TEXTURE_FILE: &str = ".ktx2";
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

// Written with its tag. Read by hand in `Step::read`, because a reader that finds the
// tag for itself can no longer say which field it refused.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Op {
	Revolve(Revolve),
	Fit(Fit),
	Warp(Warp),
	Texture(Texture),
	Material(Material),
}

/// The shape of a basis, and the cameras, that explain traces of several views.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Fit {
	/// The locked basis.
	pub mesh: String,
	/// The locked traces.
	pub views: String,
	/// What each view counts, in the order of the traces. Left out: all the same.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub weights: Option<Vec<f64>>,
	pub camera_distance_m: f64,
	#[serde(default = "Fit::max_sigma")]
	pub max_sigma: f64,
	#[serde(default = "Fit::iterations")]
	pub iterations: usize,
}

/// A smooth move of a fitted surface towards what the fit left over.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Warp {
	/// An earlier fit step.
	pub mesh: String,
	/// Regions of the basis that do not move at all.
	#[serde(default)]
	pub pins: Vec<String>,
	pub field: Field,
	pub max_mm: f64,
	/// Regions with a limit of their own instead of `maxMm`.
	#[serde(default)]
	pub region_max_mm: BTreeMap<String, f64>,
	#[serde(default = "Warp::spread_mm")]
	pub spread_mm: f64,
}

/// What makes a move smooth.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Field {
	Biharmonic,
}

impl Fit {
	const fn max_sigma() -> f64 {
		2.5
	}

	const fn iterations() -> usize {
		10
	}
}

impl Warp {
	const fn spread_mm() -> f64 {
		12.
	}
}

/// Rings of points around the up axis, joined row to row into a welded surface.
///
/// Columns run with the angle, from +X towards -Z, and rows in the order given. The
/// front of the surface is on the right of that walk with the axis on the left: rows
/// listed bottom to top face away from the axis, rows listed top to bottom face it.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Revolve {
	pub profile: Profile,
	/// Leave out for a closed ring. An arc leaves both ends open.
	#[serde(skip_serializing_if = "Option::is_none")]
	pub arc_deg: Option<Arc>,
	pub uv: UvRect,
}

/// The fields of a revolve beside its profile.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Frame {
	#[serde(default)]
	arc_deg: Option<Arc>,
	uv: UvRect,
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

#[derive(Clone, Debug, PartialEq, Serialize)]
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

/// Rings given one by one, first row to last. A radius of zero is a pole. The order
/// decides the front: list rows bottom to top for a surface seen from outside.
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

#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Texture {
	pub file: String,
	pub encoding: Encoding,
	pub source: Source,
}

/// The fields of a texture beside its source.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct Stored {
	file: String,
	encoding: Encoding,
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

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Source {
	/// Pixels from the lock file.
	Input { name: String },
	/// The ramp that the second UV set of every mesh indexes by open sky.
	VisibilityRamp {},
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Locked {
	name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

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
	/// The named parts of the file. Exactly one in this version.
	pub nodes: Vec<Node>,
	#[serde(default)]
	pub checks: Checks,
}

/// One named part of a file: a surface at one level with its material.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Node {
	pub name: String,
	/// The step that makes the surface.
	pub mesh: String,
	#[serde(default)]
	pub level: usize,
	pub material: String,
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

/// A texture step as a material names it.
#[derive(Clone, Copy, Debug)]
pub struct Bound<'a> {
	pub id: &'a str,
	pub texture: &'a Texture,
}

/// The textures of one material, found among the steps before it.
#[derive(Clone, Copy, Debug, Default)]
pub struct Maps<'a> {
	pub colour: Option<Bound<'a>>,
	pub normal: Option<Bound<'a>>,
	pub visibility: Option<Bound<'a>>,
}

impl<'a> Maps<'a> {
	pub fn all(&self) -> impl Iterator<Item = Bound<'a>> {
		[self.colour, self.normal, self.visibility]
			.into_iter()
			.flatten()
	}
}

/// What makes a surface.
#[derive(Clone, Copy, Debug)]
pub enum Shape<'a> {
	Revolve(&'a Revolve),
	Solved(Solve<'a>),
}

/// A fitted surface, and the warp that came after if one did.
#[derive(Clone, Copy, Debug)]
pub struct Solve<'a> {
	/// The id of the fit step.
	pub id: &'a str,
	pub fit: &'a Fit,
	pub warp: Option<&'a Warp>,
}

impl<'a> Shape<'a> {
	pub fn levels(&self) -> usize {
		match self {
			Self::Revolve(shape) => shape.levels(),
			Self::Solved(_) => 1,
		}
	}

	pub fn revolve(&self) -> Option<&'a Revolve> {
		match self {
			Self::Revolve(shape) => Some(shape),
			Self::Solved(_) => None,
		}
	}
}

/// One node of one output with everything it names, found once so that nothing
/// looks a step up by its name again.
#[derive(Clone, Copy, Debug)]
pub struct Resolved<'a> {
	/// Where the output sits in `outputs`.
	pub index: usize,
	pub output: &'a Output,
	pub node: &'a Node,
	/// Where the step that makes the surface sits in `steps`.
	pub step: usize,
	pub shape: Shape<'a>,
	pub material: &'a Material,
	pub maps: Maps<'a>,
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

	fn read(mut fields: Map<String, Value>) -> std::result::Result<Self, Fault> {
		let (curve, rest) = tagged(&mut fields, "profile", "curve", &CURVES)?;
		let profile = match curve.as_str() {
			"superellipse" => strict::read(rest).map(Profile::Superellipse),
			_ => strict::read(rest).map(Profile::Rows),
		}
		.map_err(|fault| fault.under("profile"))?;
		let Frame { arc_deg, uv } = strict::read(Value::Object(fields))?;
		Ok(Self {
			profile,
			arc_deg,
			uv,
		})
	}
}

impl Texture {
	fn read(mut fields: Map<String, Value>) -> std::result::Result<Self, Fault> {
		let (kind, rest) = tagged(&mut fields, "source", "kind", &SOURCES)?;
		let source = match kind.as_str() {
			"input" => strict::read(rest).map(|Locked { name }| Source::Input { name }),
			_ => strict::read(rest).map(|Nothing {}| Source::VisibilityRamp {}),
		}
		.map_err(|fault| fault.under("source"))?;
		let Stored { file, encoding } = strict::read(Value::Object(fields))?;
		Ok(Self {
			file,
			encoding,
			source,
		})
	}
}

/// Takes the object at `field` out of `fields` and the name its `tag` gives, which
/// must be one of `known`. Returns that name and the object's other fields.
fn tagged(
	fields: &mut Map<String, Value>,
	field: &str,
	tag: &str,
	known: &[&str],
) -> std::result::Result<(String, Value), Fault> {
	let Some(value) = fields.remove(field) else {
		return Err(Fault::at(field, format!("missing field `{field}`")));
	};
	let Value::Object(mut inner) = value else {
		return Err(Fault::at(
			field,
			format!("`{field}` must be an object with a `{tag}`"),
		));
	};

	match inner.remove(tag) {
		Some(Value::String(name)) if known.contains(&name.as_str()) => {
			Ok((name, Value::Object(inner)))
		}
		found => Err(Fault::at(
			join(field, tag),
			format!(
				"`{tag}` is {}, and must be one of {}",
				found.unwrap_or_default(),
				known.join(", ")
			),
		)),
	}
}

impl Recipe {
	/// Reads the text an agent wrote. Every failure names the step and the field.
	pub fn parse(text: &str) -> Result<Self> {
		let value = strict::parse(text).map_err(|fault| {
			let failure = invalid(
				format!("the recipe is not JSON this tool reads: {}", fault.message),
				"fix the text at that place; a key may appear once in an object",
			);

			if fault.path.is_empty() {
				failure
			} else {
				failure.field(fault.path)
			}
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
				let path = format!("outputs[{index}]");
				strict::read(value).map_err(|fault| {
					invalid(format!("output {index}: {}", fault.message), DESCRIBE)
						.field(join(&path, &fault.path))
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

	// A step may name only the steps before it, so a recipe reads from top to bottom.
	fn earlier(&self, before: usize, id: &str) -> Option<(usize, &Op)> {
		let steps = self.steps[..before].iter().enumerate();
		steps
			.rev()
			.find(|(_, step)| step.id == id)
			.map(|(index, step)| (index, &step.op))
	}

	/// The textures that the material at `steps[step]` names.
	pub fn maps<'a>(&'a self, step: usize, material: &'a Material) -> Result<Maps<'a>> {
		let at = At {
			step: &self.steps[step].id,
			path: format!("steps[{step}]"),
		};
		let find = |field: &str, id: &'a Option<String>, wanted: Encoding| {
			let Some(id) = id else { return Ok(None) };

			match self.earlier(step, id) {
				Some((_, Op::Texture(texture))) if texture.encoding == wanted => {
					Ok(Some(Bound { id, texture }))
				}
				_ => {
					let encoding = json!(wanted);
					let wanted = format!("an earlier texture step with encoding {encoding}");
					Err(at.missing(field, id, &wanted))
				}
			}
		};
		Ok(Maps {
			colour: find("colour", &material.colour, Encoding::Colour)?,
			normal: find("normal", &material.normal, Encoding::Normal)?,
			visibility: find("visibility", &material.visibility, Encoding::Data)?,
		})
	}

	/// What the step at `steps[step]` makes, if that is a surface.
	pub fn shape(&self, step: usize) -> Result<Option<Shape<'_>>> {
		let Step { id, op } = &self.steps[step];

		Ok(match op {
			Op::Revolve(shape) => Some(Shape::Revolve(shape)),
			Op::Fit(fit) => Some(Shape::Solved(Solve {
				id,
				fit,
				warp: None,
			})),
			Op::Warp(warp) => {
				let Some((index, Op::Fit(fit))) = self.earlier(step, &warp.mesh) else {
					let at = At {
						step: id,
						path: format!("steps[{step}]"),
					};
					return Err(at.missing("mesh", &warp.mesh, "an earlier fit step"));
				};
				Some(Shape::Solved(Solve {
					id: &self.steps[index].id,
					fit,
					warp: Some(warp),
				}))
			}
			Op::Texture(_) | Op::Material(_) => None,
		})
	}

	/// Every node of every output with the steps it names, in the order of `outputs`.
	pub fn resolve(&self) -> Result<Vec<Resolved<'_>>> {
		let mut found = Vec::new();

		for (index, output) in self.outputs.iter().enumerate() {
			for (place, node) in output.nodes.iter().enumerate() {
				let at = At {
					step: &node.mesh,
					path: format!("outputs[{index}].nodes[{place}]"),
				};
				let all = self.steps.len();
				let missing = || at.missing("mesh", &node.mesh, "a step that makes a surface");
				let (step, _) = self.earlier(all, &node.mesh).ok_or_else(missing)?;
				let shape = self.shape(step)?.ok_or_else(missing)?;

				if node.level >= shape.levels() {
					let last = shape.levels() - 1;
					return Err(at
						.missing("level", &node.level.to_string(), "a level of that step")
						.measured(node.level)
						.allowed(json!([0, last])));
				}

				let Some((lit, Op::Material(material))) = self.earlier(all, &node.material) else {
					return Err(at.missing("material", &node.material, "a material step"));
				};
				found.push(Resolved {
					index,
					output,
					node,
					step,
					shape,
					material,
					maps: self.maps(lit, material)?,
				});
			}
		}

		Ok(found)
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
		self.solves()?;
		let mut files = BTreeSet::new();
		let mut ids = BTreeSet::new();

		for (index, step) in self.steps.iter().enumerate() {
			let at = At {
				step: &step.id,
				path: format!("steps[{index}]"),
			};
			name(&step.id).map_err(|why| at.refuse("id", &why))?;

			match &step.op {
				Op::Revolve(shape) => shape.validate(&at)?,
				Op::Fit(fit) => fit.validate(&at)?,
				Op::Warp(warp) => {
					warp.validate(&at)?;
					self.shape(index)?;
				}
				Op::Texture(texture) => {
					file(&texture.file, TEXTURE_FILE, &mut files)
						.map_err(|why| at.refuse("file", &why))?;
				}
				Op::Material(material) => {
					material.validate(&at)?;
					self.maps(index, material)?;
				}
			}

			if !ids.insert(step.id.as_str()) {
				return Err(at.refuse("id", "another step already has this id"));
			}
		}

		for (index, output) in self.outputs.iter().enumerate() {
			let path = format!("outputs[{index}]");
			let refuse = |field: &str, why: &str| {
				invalid(
					format!("`{field}` of output `{}` {why}", output.file),
					"change that value",
				)
				.field(format!("{path}.{field}"))
			};
			file(&output.file, MODEL_FILE, &mut files).map_err(|why| refuse("file", &why))?;

			if output.nodes.len() != MAX_NODES {
				return Err(Failure::new(
					Code::LimitExceeded,
					format!(
						"`{}` names {} nodes, and this version publishes one node a file",
						output.file,
						output.nodes.len()
					),
					"give each part its own output, each with one entry in `nodes`",
				)
				.field(format!("{path}.nodes"))
				.measured(output.nodes.len())
				.allowed(json!([MAX_NODES, MAX_NODES])));
			}

			for (place, node) in output.nodes.iter().enumerate() {
				label(&node.name).map_err(|why| refuse(&format!("nodes[{place}].name"), &why))?;
			}
		}

		let resolved = self.resolve()?;

		for part in &resolved {
			part.validate()?;
		}

		self.unused(&resolved)
	}

	// Each may take a second, and no count of points says so before a basis is read.
	fn solves(&self) -> Result<()> {
		let solves = |step: &&Step| matches!(step.op, Op::Fit(_) | Op::Warp(_));
		let found = self.steps.iter().filter(solves).count();

		if found <= MAX_SOLVES {
			return Ok(());
		}

		Err(Failure::new(
			Code::LimitExceeded,
			format!("the recipe holds {found} fits and warps"),
			"put some of them in a recipe of their own",
		)
		.field("steps")
		.measured(found)
		.allowed(json!([0, MAX_SOLVES])))
	}

	// A step or level that nothing publishes is a typo more often than a plan.
	fn unused(&self, resolved: &[Resolved]) -> Result<()> {
		let mut used = BTreeSet::new();

		for part in resolved {
			used.insert((part.node.mesh.as_str(), part.node.level));
			used.insert((part.node.material.as_str(), 0));
			used.extend(part.maps.all().map(|bound| (bound.id, 0)));

			if let Shape::Solved(solve) = part.shape {
				used.insert((solve.id, 0));
			}
		}

		for (index, step) in self.steps.iter().enumerate() {
			let levels = match &step.op {
				Op::Revolve(shape) => shape.levels(),
				Op::Fit(_) | Op::Warp(_) | Op::Texture(_) | Op::Material(_) => 1,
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
		let path = format!("steps[{index}]");
		let Value::Object(mut fields) = value else {
			return Err(invalid(
				format!("step {index} must be an object"),
				"write it as {\"id\": \"name\", \"op\": \"revolve\"} with that operation's fields",
			)
			.field(path));
		};
		let Some(Value::String(id)) = fields.remove("id") else {
			return Err(invalid(
				format!("step {index} has no `id`"),
				"give it a short unique name, such as \"id\": \"body\"",
			)
			.field(format!("{path}.id")));
		};
		let refuse = |fault: Fault| {
			invalid(format!("step `{id}`: {}", fault.message), DESCRIBE)
				.step(&id)
				.field(join(&path, &fault.path))
		};
		let named = fields.remove("op");
		let op = match named.as_ref().and_then(Value::as_str) {
			Some("revolve") => Revolve::read(fields).map(Op::Revolve),
			Some("fit") => strict::read(Value::Object(fields)).map(Op::Fit),
			Some("warp") => strict::read(Value::Object(fields)).map(Op::Warp),
			Some("texture") => Texture::read(fields).map(Op::Texture),
			Some("material") => strict::read(Value::Object(fields)).map(Op::Material),
			_ => {
				let found = named.unwrap_or_default();
				return Err(refuse(Fault::at(
					"op",
					format!("`op` is {found}, which is not an operation"),
				))
				.allowed(json!(OPERATIONS)));
			}
		}
		.map_err(refuse)?;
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

/// Whether a recipe can give a published file this name. One folder receives every file, so
/// a name can neither leave it nor hide in it.
pub fn names_file(file: &str, extension: &str) -> bool {
	let stem = file.strip_suffix(extension).unwrap_or_default();
	let plain = stem
		.chars()
		.all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.');
	plain && !stem.is_empty() && !stem.starts_with('.') && file.len() <= MAX_NAME
}

// Names are compared without case, because some filesystems would write both to one file.
fn file(
	file: &str,
	extension: &str,
	taken: &mut BTreeSet<String>,
) -> std::result::Result<(), String> {
	if !names_file(file, extension) {
		return Err(format!(
			"must be a plain file name ending in `{extension}`, without folders"
		));
	}

	if !taken.insert(file.to_ascii_lowercase()) {
		return Err(
			"repeats the name of another published file, or differs from it only by case".into(),
		);
	}

	Ok(())
}

/// How to bring a level under `limit` triangles: a segment count that does, or, when
/// even the fewest segments hold more, the smallest limit these rows allow.
pub fn thinner(grid: &Grid, limit: usize, level: usize, step: &str) -> String {
	let fit = limit / grid.per_segment();
	let least = grid.least_segments();

	if fit >= least {
		return format!("set `segments` of level {level} in step `{step}` to {fit} or fewer");
	}

	let floor = least * grid.per_segment();
	format!(
		"no `segments` value fits: the fewest, {least}, already hold {floor} triangles with the \
		 rows of level {level} in step `{step}`. Use fewer rows there, or raise the limit to {floor} \
		 or more"
	)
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

		for level in 0..self.levels() {
			let grid = Grid::of(self, level);
			let path = format!("profile.levels[{level}]");
			at.count(
				&format!("{path}.segments"),
				grid.segments,
				[grid.least_segments(), MAX_SEGMENTS],
			)?;
			let triangles = grid.triangles();

			if triangles > MAX_TRIANGLES {
				return Err(Failure::new(
					Code::LimitExceeded,
					format!(
						"level {level} of step `{}` has {triangles} triangles",
						at.step
					),
					thinner(&grid, MAX_TRIANGLES, level, at.step),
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

impl Fit {
	fn validate(&self, at: &At) -> Result<()> {
		at.range("cameraDistanceM", self.camera_distance_m, CAMERA_DISTANCE_M)?;
		at.range("maxSigma", self.max_sigma, MAX_SIGMA)?;
		at.count("iterations", self.iterations, ITERATIONS)?;

		for (view, &weight) in self.weights.iter().flatten().enumerate() {
			at.range(&format!("weights[{view}]"), weight, VIEW_WEIGHT)?;
		}

		Ok(())
	}
}

impl Warp {
	fn validate(&self, at: &At) -> Result<()> {
		at.range("maxMm", self.max_mm, MAX_MOVE_MM)?;
		at.range("spreadMm", self.spread_mm, SPREAD_MM)?;

		for (region, &limit) in &self.region_max_mm {
			at.range(&format!("regionMaxMm.{region}"), limit, MAX_MOVE_MM)?;

			if self.pins.contains(region) {
				return Err(at.refuse(
					&format!("regionMaxMm.{region}"),
					"limits a region that `pins` holds still",
				));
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
	fn validate(&self, at: &At) -> Result<()> {
		label(&self.name).map_err(|why| at.refuse("name", &why))?;
		at.range("roughness", self.roughness, [0., 1.])?;

		for (axis, channel) in self.colour_factor.into_iter().flatten().enumerate() {
			at.range(&format!("colourFactor[{axis}]"), channel, [0., 1.])?;
		}

		Ok(())
	}
}

impl Resolved<'_> {
	/// The lattice of a revolve. A fitted surface has the triangles of its basis.
	pub fn grid(&self) -> Option<Grid> {
		let shape = self.shape.revolve()?;
		Some(Grid::of(shape, self.node.level))
	}

	/// The name of what this node builds, as `rebuilt` and `reused` list it.
	pub fn result(&self) -> String {
		format!("{}[{}]", self.node.mesh, self.node.level)
	}

	fn validate(&self) -> Result<()> {
		let at = At {
			step: &self.node.mesh,
			path: format!("outputs[{}]", self.index),
		};
		let checks = &self.output.checks;

		if let Some(size) = checks.size_mm {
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

		// What a basis holds is counted once it is read.
		let (Some(limit), Some(grid)) = (checks.max_triangles, self.grid()) else {
			return Ok(());
		};
		let triangles = grid.triangles();

		if triangles <= limit {
			return Ok(());
		}

		// Counted before anything is built, because the lattice alone decides it.
		Err(Failure::new(
			Code::CheckFailed,
			format!(
				"`{}` would hold {triangles} triangles, above its budget of {limit}",
				self.output.file
			),
			thinner(&grid, limit, self.node.level, &self.node.mesh),
		)
		.step(&self.node.mesh)
		.field(format!("{}.checks.maxTriangles", at.path))
		.measured(triangles)
		.allowed(json!([0, limit])))
	}
}
