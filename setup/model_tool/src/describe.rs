//! What an agent needs before writing a recipe: fields, units, limits and failures.
//! Limits come from the constants that validation enforces.
use crate::{
	evaluate::MAX_RAY_TESTS,
	failure::{Code, Failure, Result},
	recipe::{
		EXPONENT, MAX_LEVELS, MAX_LOBES, MAX_METRES, MAX_NODES, MAX_ROWS, MAX_SEGMENTS, MAX_STEPS,
		MAX_TRIANGLES, MAX_WAVES, OPERATIONS, VERSION,
	},
	store::{CACHE_BYTES, REVISIONS_KEPT},
};
use serde_json::{Value, json};

/// A worked recipe with the name it is shown under.
pub struct Example {
	pub name: &'static str,
	pub recipe: &'static str,
}

fn revolve() -> Value {
	let [low, high] = EXPONENT;
	json!({
		"makes": "a welded surface of rings around the up axis, one mesh per level, with \
			smooth normals, corner tangents and open-sky visibility in the second UV set",
		"facing": "columns run with the angle, from +X towards -Z, and rows in the order \
			given. The front is on the right of that walk with the axis on the left: rows \
			listed bottom to top face away from the axis, rows listed top to bottom face it. \
			A superellipse runs bottom to top. `outwardShare` in every reply says which way \
			the result faces",
		"fields": {
			"profile": "required. {\"curve\": \"superellipse\"} or {\"curve\": \"rows\"}, below",
			"arcDeg": "optional {start, sweep} in degrees from +X towards -Z; sweep above 0 \
				and below 360. Left out: a closed ring",
			"uv": "required {origin: [u, v], size: [width, height]}: the part of the texture \
				the surface fills, in fractions with v up",
		},
		"profile superellipse": {
			"makes": "a rounded solid between a bottom and a top pole",
			"wear": format!("exponent on the side outline, {low} to {high}, default 1 (an ellipse)"),
			"shoulder": format!("exponent on the outline from above, {low} to {high}, default 1"),
			"flattening": format!("exponent on the height, {low} to {high}, default 1"),
			"lobes": format!(
				"up to {MAX_LOBES} of {{amplitude -1..1, waves 1..{MAX_WAVES}, heightPhase \
				 default 0, wave \"cos\"|\"sin\"}}: radius *= 1 + radius * amplitude * \
				 wave(waves * angle + heightPhase * z), z from -1 to 1"
			),
			"taper": "depth grows by this fraction across the unit width, -1..1, default 0",
			"tilt": "height grows by this fraction across the unit depth, -1..1, default 0",
			"twistM": "metres added at the corners of the unit outline, -1..1, default 0",
			"halfSizeM": format!("required [x, y, z] half sizes in metres, above 0 to {MAX_METRES}"),
			"levels": format!(
				"required, 1 to {MAX_LEVELS} of {{segments 3..{MAX_SEGMENTS}, sections \
				 2..{MAX_ROWS}}}; triangles = 2 * segments * (sections - 1)"
			),
		},
		"profile rows": {
			"makes": "rings given one by one from the first row to the last",
			"levels": format!(
				"required, 1 to {MAX_LEVELS} of {{segments, rows}}; each row is {{radiusM \
				 0..{MAX_METRES}, heightM, v 0..1}}; 2 to {MAX_ROWS} rows; a radius of 0 on the \
				 first or last row closes it to a pole; triangles = 2 * segments * (rows - 1), \
				 less segments per pole. List rows bottom to top for a surface seen from outside"
			),
		},
		"limits": {
			"trianglesPerLevel": MAX_TRIANGLES,
			"visibilityTests": format!(
				"{MAX_RAY_TESTS} for all levels of a recipe together. A level costs about \
				 triangles squared times two; `check` gives the count and the seconds it means"
			),
		},
		"failures": [
			"limit-exceeded: a number is outside its range; `allowed` holds the range",
			"invalid-geometry: two rows or two columns coincide once stored in single \
			 precision; `field` names the row",
			"check-failed: the file misses `checks` of its output; `next` holds an edit that \
			 was tried and passes, or says that no value of that field can",
		],
	})
}

fn texture() -> Value {
	json!({
		"makes": "one KTX2 file with a full mip chain, shared by every output that names it",
		"fields": {
			"file": "required plain file name ending in .ktx2",
			"encoding": "required. \"colour\": sRGB, BC7. \"normal\": tangent space, BC5. \
				\"data\": plain numbers, BC7",
			"source": "required. {\"kind\": \"input\", \"name\": NAME} reads pixels that the \
				lock file lists. {\"kind\": \"visibilityRamp\"} is the 256 by 256 ramp that the \
				second UV set of every mesh indexes",
		},
		"lock": "the file `inputs` names, beside the recipe: {\"version\": 1, \"inputs\": \
			{NAME: {\"kind\": \"rgb8\", \"file\": PATH, \"sha256\": HEX, \"width\": N, \
			\"height\": N}}}. rgb8 is rows of red, green, blue bytes from the top left, \
			a power of two a side, at least as wide as tall. The file must be a regular file \
			of exactly width * height * 3 bytes",
		"encoder": "the first `ktx` on PATH, tested with KTX-Software 4.4.2. The digest of \
			that program and the options it is given are part of every texture's name, so \
			another encoder or another setting is another revision. `summary` shows it as \
			`codec`",
		"failures": [
			"invalid-input: a file is missing, leaves the folder, is not a regular file, has \
			 another length than declared, or no longer has its digest",
			"codec-failed: no `ktx` is on PATH, or it refused the pixels; the message quotes it",
		],
	})
}

fn material() -> Value {
	json!({
		"makes": "how a surface is lit. Not a metal",
		"fields": {
			"name": "required name of the material in the file",
			"roughness": "required, 0 to 1",
			"colourFactor": "optional linear [r, g, b], each 0 to 1",
			"colour": "optional id of an earlier texture step with encoding colour",
			"normal": "optional id of an earlier texture step with encoding normal",
			"visibility": "optional id of an earlier texture step with encoding data, read \
				through the second UV set",
		},
		"failures": ["unknown-reference: a texture id is missing, later, or of another encoding"],
	})
}

fn overview(examples: &[Example]) -> Value {
	json!({
		"recipe": {
			"version": VERSION,
			"units": "metres, degrees, +Y up, right-handed; sizes in checks are millimetres",
			"fields": {
				"version": "required, 1",
				"inputs": "optional path of a lock file beside the recipe",
				"steps": format!(
					"required, 1 to {MAX_STEPS} of {{id, op, fields of that operation}}. A \
					 step may name only earlier steps. Every step and level must be used"
				),
				"outputs": format!(
					"required list of {{file (.glb), nodes, checks}}. File names must differ \
					 by more than case. `nodes` is a list of {{name (of the node in the file), \
					 mesh (a revolve step), level (default 0), material (a material step)}} \
					 and holds exactly {MAX_NODES} entry in this version"
				),
				"checks": "optional {sizeMm: {target: [x, y, z], tolerance}, maxTriangles}; \
					measured on the reloaded file, and a failed check publishes nothing",
			},
			"operations": OPERATIONS,
			"text": "one JSON object, UTF-8, at most 4 MiB. A key may appear once in an object",
			"laterVersions": "a tool that allows more nodes in a file, or more operations, \
				reads a version 1 recipe as it stands and builds the same files: version 1 is \
				the case of one node. A recipe that uses what this tool does not know must say \
				a later version, which this tool refuses with unsupported-version",
		},
		"commands": {
			"describe [OPERATION]": "this text, or one operation's fields",
			"check RECIPE": "validate the recipe and its inputs; say what a run would build \
				and how much work that is",
			"run RECIPE --out FOLDER [--parent REVISION]": "evaluate as one transaction and \
				publish a revision. Two runs into one folder take turns. With --parent, publish \
				only if that revision is still current, else fail with parent-moved",
			"query FOLDER status": "the current revision and how the last run ended",
			"query FOLDER summary": "named parts, files, results, inputs, tool and codec",
			"query FOLDER measure PART": "size, bounds, area, volume of a closed part, which \
				way it faces, counts and open edges",
			"query FOLDER budget": "every check with its measured value, and bytes by file",
			"query FOLDER changes [--from REVISION]": "edits by step id and file name, changed \
				inputs, rebuilt results, added, changed and removed files, and changed sizes. \
				Without --from, the current revision against the one it replaced",
			"query FOLDER section PART --axis x|y|z --at-mm N": "the outline on a plane, from \
				the lowest to the highest point of the part, both included",
			"bench PARENT EDITED": "time the edit from PARENT to EDITED in fresh processes, \
				with the load average of the host before and after",
		},
		"options": {
			"--revision REVISION": "for query, except status: an earlier revision, or the \
				start of its name",
			"--pretty": "indent the reply",
		},
		"replies": "one JSON object on standard output, for every command and every mistake. \
			ok: true with the answer, or ok: false with error: {code, step, field, message, \
			measured, allowed, next, related}. `field` is the path of the value at fault, such \
			as steps[0].profile.wear. `related` holds further failed checks, largest miss \
			first. The exit status is 1 on failure",
		"store": {
			"layout": "FOLDER/head.json names the current revision; FOLDER/revisions/REVISION \
				holds its files and revision.json; FOLDER/cache holds step results. A folder \
				that holds anything else is refused",
			"integrity": "a cached result carries its digest and is checked when read; a \
				revision that is published again is checked against the digests in its record. \
				Damage fails with invalid-store and the path to move away, and is never published",
			"cacheBytes": CACHE_BYTES,
			"revisionsKept": REVISIONS_KEPT,
		},
		"examples": examples
			.iter()
			.map(|example| {
				let recipe: Value = serde_json::from_str(example.recipe).unwrap_or_default();
				json!({"name": example.name, "recipe": recipe})
			})
			.collect::<Vec<_>>(),
	})
}

pub fn answer(topic: Option<&str>, examples: &[Example]) -> Result<Value> {
	match topic {
		None => Ok(overview(examples)),
		Some("revolve") => Ok(revolve()),
		Some("texture") => Ok(texture()),
		Some("material") => Ok(material()),
		Some(other) => Err(Failure::new(
			Code::Usage,
			format!("there is no operation `{other}`"),
			"name one of the allowed, or leave it out for the overview",
		)
		.allowed(json!(OPERATIONS))),
	}
}
