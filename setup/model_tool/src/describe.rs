//! What an agent needs before writing a recipe or a camera: fields, units, limits and
//! failures. Limits come from the constants that validation enforces.
use crate::{
	bake,
	basis::{MARKS, MAX_FACES, MAX_MODES, MAX_POINTS, MAX_REGIONS},
	camera::{self, AMBIENT, CLIP, DISTANCE_M, EXPOSURE, FOV_DEG, INTENSITY, MAX_NAME, SIDE},
	cloth,
	evaluate::MAX_RAY_TESTS,
	failure::{Code, Failure, Result},
	fit::MAX_TURN_DEG,
	picture::{SHEET_SIDE, THRESHOLD, VIEWS},
	recipe::{
		CAMERA_DISTANCE_M, EXPONENT, ITERATIONS, MAX_LEVELS, MAX_LOBES, MAX_METRES, MAX_MOVE_MM,
		MAX_NODES, MAX_ROWS, MAX_SEGMENTS, MAX_SIGMA, MAX_SOLVES, MAX_STEPS, MAX_TRIANGLES,
		MAX_WAVES, OPERATIONS, SPREAD_MM, VERSION, VIEW_WEIGHT,
	},
	serve::{MAX_LINE, SERVED},
	store::{CACHE_BYTES, REVISIONS_KEPT},
	studio::GROUND_SPAN,
	trace::{LEAST_MARKS, MAX_HELD_OUT, OUTLINE, VIEWS as VIEWS_FITTED},
};
use serde_json::{Value, json};

/// Topics that are not operations of a recipe.
const CAMERA: &str = "camera";
const BAKE: &str = "bake";
const COVERAGE: &str = "coverage";
const CLOTH: &str = "cloth";
/// Non-operation topics accepted by `describe`.
pub const EXTRA_TOPICS: [&str; 4] = [CAMERA, BAKE, COVERAGE, CLOTH];
/// A camera that shows a part about a metre tall, which `describe camera` prints.
pub const CAMERA_EXAMPLE: &str = r#"{"version": 1, "name": "front", "eyeM": [0, 0.6, 3],
	"targetM": [0, 0.5, 0], "fovYDeg": 30, "size": [512, 512]}"#;

/// A worked recipe with the name it is shown under.
pub struct Example {
	pub name: &'static str,
	pub recipe: &'static str,
	/// Whether it has a fit with a warp after it, for `bench fit`.
	pub fits: bool,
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
				"{MAX_RAY_TESTS} for all levels of a recipe together. A level counts for about \
				 triangles squared times two; `check` gives the count, and the seconds of one \
				 core that the rays take"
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

fn basis_file() -> Value {
	json!({
		"kind": "basis",
		"layout": "the bytes LKSB, then little-endian: u32 1, u32 length of the header, the \
			header (one JSON object, padded with spaces to a multiple of 4), f32 points[points][3] \
			in metres, u32 corners[faces][3] counter-clockwise from outside, f32 uv[faces][3][2], \
			f32 modes[modes][points][3]",
		"header": {
			"points": format!("number of welded points, at most {MAX_POINTS}"),
			"faces": format!("number of triangles, at most {MAX_FACES}"),
			"sigma": format!("one standard deviation of each mode, 1 to {MAX_MODES} of them"),
			"marks": format!(
				"the point of each mark, {} to {}, in the order that traces list them",
				MARKS[0], MARKS[1]
			),
			"span": "two marks. Errors are given as a share of the distance between them: for a \
				head, take the hairline and the chin",
			"regions": format!("up to {MAX_REGIONS} of {{NAME: [points]}} for pins and limits"),
		},
		"modes": "take out of every mode what moves, turns or scales the whole; a camera \
			does that too, and a fit could not tell the two apart",
	})
}

fn traces_file() -> Value {
	json!({
		"kind": "traces",
		"layout": "one JSON object: {version: 1, views, heldOut}. Pixels run right and down from \
			the top left corner of the picture",
		"views": format!(
			"{} to {} of {{name, sizePx: [width, height], camera, marksPx: one [x, y] for each \
			 mark of the basis or null where it is hidden, at least {LEAST_MARKS} visible, \
			 outlinePx: {} to {} [x, y] around the whole thing}}",
			VIEWS_FITTED[0], VIEWS_FITTED[1], OUTLINE[0], OUTLINE[1]
		),
		"heldOut": format!(
			"up to {MAX_HELD_OUT} of the same. They move nothing in the shape. Only their camera \
			 is found, from their own marks, and the report says how well the shape explains them"
		),
		"camera": format!(
			"{{yawDeg (0 from the front, 90 from +X), pitchDeg (up), rollDeg, fovYDeg, targetM \
			 default the middle of the basis}}: about where the eye was. A fit may turn it by \
			 {MAX_TURN_DEG} degrees at most"
		),
	})
}

fn fit() -> Value {
	json!({
		"makes": "the shape of a basis and the cameras that together explain marks and outlines \
			traced in several views. The same bytes on any number of threads",
		"fields": {
			"mesh": "required name of a locked input of kind basis",
			"views": "required name of a locked input of kind traces",
			"weights": format!(
				"optional: what each view counts, {} to {}, in the order of the traces; default \
				 1 each",
				VIEW_WEIGHT[0], VIEW_WEIGHT[1]
			),
			"cameraDistanceM": format!(
				"required first guess of the distance from eye to target, {} to {}",
				CAMERA_DISTANCE_M[0], CAMERA_DISTANCE_M[1]
			),
			"maxSigma": format!(
				"optional: how many standard deviations any mode may go, {} to {}, default 2.5",
				MAX_SIGMA[0], MAX_SIGMA[1]
			),
			"iterations": format!(
				"optional passes over cameras and shape, {} to {}, default 10",
				ITERATIONS[0], ITERATIONS[1]
			),
		},
		"lock": "{\"kind\": \"basis\" or \"traces\", \"file\": PATH, \"sha256\": HEX, \"bytes\": N}",
		"files": [basis_file(), traces_file()],
		"reply": "`solves` in the reply of a run, and in full in `query FOLDER summary`: for \
			every view the error of its marks in percent of the span, the error of its outline, \
			the overlap of the two outlines (iou, 1 is all) and its camera. Judge by heldOut: a \
			fit can always please the views it was given",
		"limits": format!("{MAX_SOLVES} fits and warps in one recipe"),
		"failures": [
			"swapped-camera: a trace fits the camera of another view far better than its own. \
			 `measured` names both views and what each misses by; exchange their cameras or their \
			 traces. Nothing is published",
			"inconsistent-views: one view fits no camera near its own, as when it is mirrored, \
			 its marks are in another order, or it shows something else. Nothing is published",
			"invalid-input: a file does not read; `field` names the place in it",
			"invalid-geometry: the fitted surface folds over itself",
		],
	})
}

fn warp() -> Value {
	json!({
		"makes": "a smooth move of a fitted surface towards the marks and outlines that the fit \
			left over, which no mode of its basis can reach. An edit of a warp keeps the fit",
		"fields": {
			"mesh": "required id of an earlier fit step",
			"pins": "optional regions of the basis that do not move at all; the move dies away \
				towards them. `pinDriftM` in the reply is measured, and is 0",
			"field": "required, \"biharmonic\": bends as a thin plate does",
			"maxMm": format!(
				"required: no point moves farther, {} to {}",
				MAX_MOVE_MM[0], MAX_MOVE_MM[1]
			),
			"regionMaxMm": "optional {REGION: millimetres} instead of maxMm in that region, eased \
				in around it",
			"spreadMm": format!(
				"optional: how far a pull is felt, {} to {}, default 12",
				SPREAD_MM[0], SPREAD_MM[1]
			),
		},
		"failures": [
			"unknown-reference: a region is not in the basis; `allowed` lists those that are",
			"invalid-geometry: the move folds the surface; raise spreadMm or lower maxMm",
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
		"encoder": "the one in this tool, which needs no other program. `--encoder libktx` on \
			`check`, `run` and `bench` takes the first `ktx` on PATH instead, to compare the \
			two; it is tested with KTX-Software 4.4.2. What an encoder writes, or the digest \
			of its program, is part of every texture's name, so another encoder is another \
			revision. `summary` shows it as `codec`",
		"failures": [
			"invalid-input: a file is missing, leaves the folder, is not a regular file, has \
			 another length than declared, or no longer has its digest",
			"codec-failed: `--encoder libktx` finds no `ktx` on PATH, or that program refused \
			 the pixels; the message quotes it",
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

fn camera_commands() -> Value {
	json!({
		"query FOLDER picture PART --camera FILE [--clay]": "draw one file of the revision \
			and write a PNG. Answers its path, size, the SHA-256 of its RGBA bytes, and the \
			silhouette below",
		"query FOLDER silhouette PART --camera FILE": "what the part covers, without a \
			picture: coveredPixels (half covered or more), coverage from 0 to 1, boxPx \
			[left, top, width, height] of every pixel it touches, centrePx, and cutBy: the \
			sides of the picture that cut it off",
		"query FOLDER difference PART --camera FILE [--from REVISION] [--threshold N] [--clay]":
			format!(
				"the same file from the same camera in two revisions. Answers identical, \
				 and in steps of 1/255: mean, max, differentPixels, overThreshold (default \
				 {THRESHOLD}) and the box of what differs, with both silhouettes and three \
				 PNGs: from, to and the difference, multiplied by differenceGain, the largest whole \
				 number that keeps every channel in range. Without --from, against the revision this one replaced"
			),
		"query FOLDER turntable PART --camera FILE --views N [--clay]": format!(
			"{} to {} pictures from eyes in a circle about the target, and one sheet of \
			 them all. The light turns with the eye. Each view gives its eyeM and \
			 lightDirection, so it can be kept as a camera of its own",
			VIEWS[0], VIEWS[1]
		),
		"bench FOLDER PART --camera FILE [--clay]": "time a picture in a process that \
			keeps the part loaded, step by step, and in fresh processes, with the load \
			average of the host",
	})
}

fn camera() -> Result<Value> {
	let light = camera::Light::default();
	let example = camera::Camera::parse(CAMERA_EXAMPLE)?;
	Ok(json!({
		"makes": "a locked camera: a file that, with a revision, decides every pixel of a \
			picture on one renderer. Write it once and use it for every revision",
		"units": "metres, degrees, +Y up, right-handed; colours are linear RGB from 0 to 1",
		"fields": {
			"version": format!("required, {}", camera::VERSION),
			"name": format!("required, 1 to {MAX_NAME} of a-z, 0-9, - and _; it names the pictures"),
			"eyeM": format!(
				"required [x, y, z] of the eye, {} to {} m from the target",
				DISTANCE_M[0], DISTANCE_M[1]
			),
			"targetM": "required [x, y, z] that the eye looks at. A turntable turns about the \
				vertical line through it",
			"fovYDeg": format!("required vertical field of view, {} to {}", FOV_DEG[0], FOV_DEG[1]),
			"size": format!("required [width, height] in pixels, each {} to {}", SIDE[0], SIDE[1]),
			"exposure": format!("optional, {} to {}, default 1", EXPOSURE[0], EXPOSURE[1]),
			"light": format!(
				"optional {{direction: the way the light travels, of any length but zero, default \
				 {:?}; colour, default {:?}; intensity {} to {}, default {}; ambient {} to {}, \
				 default {}: how strongly the studio's own surroundings light the part}}",
				light.direction,
				light.colour,
				INTENSITY[0],
				INTENSITY[1],
				light.intensity,
				AMBIENT[0],
				AMBIENT[1],
				light.ambient
			),
			"backdrop": "optional colour behind the part",
			"ground": format!(
				"optional, default false. true puts a floor at the lowest point of the part, \
				 {GROUND_SPAN} times as wide as its largest side, and draws the part's shadow on it"
			),
			"edges": "optional. \"samples\" (default) takes four samples in each pixel of one \
				frame. \"overTime\" takes one, moved and mixed over frames in high dynamic range. \
				Both are the game's own settings",
		},
		"up": "+Y is up in the picture. A view straight down has -Z at its top, and one \
			straight up has +Z",
		"clip": format!(
			"nothing nearer than {} or farther than {} times the distance from eye to target \
			 is drawn",
			CLIP[0], CLIP[1]
		),
		"commands": camera_commands(),
		"part": "PART is a file name, or a node name that one file holds. A picture shows one file",
		"clay": "--clay draws the geometry with one plain material and no texture, to judge \
			form alone. It changes no outline",
		"pictures": "FOLDER/pictures/REVISION/PART@CAMERA[.clay].png, beside the revisions and \
			never inside one. PART is the file name without .glb, and CAMERA the name in the \
			camera file. Each carries a stamp in a text chunk, and goes when its revision \
			goes. A file without one that fits, such as a picture that was edited or renamed, is \
			yours: it stays, and no picture is drawn over it. A link in place of one of these \
			folders is refused, and nothing behind it is written or removed",
		"renderer": "the renderer the game draws with, on a GPU or a software adapter, without \
			a window. Every answer names the adapter. One revision and one camera give the same \
			bytes on one adapter and driver; compare pictures only from the same one",
		"limits": {
			"sheetSidePx": SHEET_SIDE,
			"views": VIEWS,
		},
		"failures": [
			"invalid-camera: the file does not read or a value is out of range; `field` names it",
			"no-adapter: this machine has nothing to draw with; `next` says what to install",
			"out-of-view: the part covers no pixel; `next` holds a target and an eye that show it",
			"unknown-part: the name matches no file, or several; `allowed` lists the files",
			"limit-exceeded: the sheet of a turntable would be too large; `next` holds a size",
			"invalid-store: a published file changed after it was published, or a record or \
			 head.json holds a name that no run writes there; nothing is drawn",
			"unknown-revision: no revision has that name, or a run dropped it while it was \
			 drawn; `allowed` lists those that are there",
			"render-failed: the renderer refused; the message quotes it",
		],
		"example": {
			"camera": example.to_value(),
			"note": "every optional field is written out with its default; a file may leave \
				them out",
		},
	}))
}

fn bake_topic() -> Value {
	json!({
		"makes": "deterministic tangent-space OpenGL normal (RGB8) and cosine-weighted \
			ambient occlusion (L8) maps from a high-poly mesh onto a UV-mapped low-poly mesh, \
			plus optional BC5/BC7 KTX2 files",
		"command": "bake --out FOLDER [--fixture patch|task-k|card | --high HIGH.glb --low LOW.glb] \
			[--size N] [--ao-rays N] [--ao-radius-m F] [--cage-m F] [--padding-px N] [--cutoff F] [--ktx2]",
		"defaults": {
			"cageM": bake::DEFAULT_CAGE_M,
			"maxRayM": 2. * bake::DEFAULT_CAGE_M,
			"aoRays": bake::DEFAULT_AO_RAYS,
			"aoRadiusM": bake::DEFAULT_AO_RADIUS_M,
			"paddingPx": bake::DEFAULT_PADDING_PX,
			"maxNormalRmsDeg": bake::MAX_NORMAL_RMS_DEG,
		},
		"limits": {
			"maxSidePx": bake::MAX_BAKE_SIDE,
		},
		"bench": "bench bake [--warmups N] [--repetitions N] [--size N] [--ao-rays N] [--ktx2]: \
			times Task K (200,000 high-poly to 20,000 low-poly triangles, 1024x1024, 16 cosine AO \
			rays per covered texel, 0.2 m radius, 8 mm cage, 6 px padding, PNG write)",
	})
}

fn coverage_topic() -> Value {
	json!({
		"makes": "alpha-cutout mipmap generation with binary-search coverage preservation and \
			per-mip coverage drift auditing down to 16x16",
		"command": "query coverage [--file FILE.png] [--size N] [--mode naive|preserved|compare] \
			[--cutoff F] [--min-mip N] [--max-drift-pp F]",
		"defaults": {
			"cutoff": bake::alpha::DEFAULT_ALPHA_CUTOFF,
			"minMipSide": bake::alpha::DEFAULT_MIN_MIP_SIDE,
			"maxDriftPp": bake::alpha::DEFAULT_MAX_DRIFT_PP,
		},
		"failures": [
			"check-failed: coverage drifted beyond maxDriftPp at a checked mip level; naive \
			 box-filtered fine-strand cards are rejected with the full per-mip table in `measured`",
		],
	})
}

fn cloth_topic() -> Value {
	json!({
		"makes": "deterministic XPBD cloth settling (Worked Recipe 2 shoulder sash: panel, \
			body/chair/self contact, 4-level fold-arc-length resampling with clearance projection, \
			and contact/penetration auditing)",
		"command": "cloth [--out FOLDER] [--fixture seated|penetrating|self-crossing] \
			[--frames N] [--substeps N] [--gap-mm F] [--self-gap-mm F] [--clearance-mm F]",
		"defaults": {
			"sizeM": cloth::fixtures::SASH_SIZE_M,
			"rows": cloth::fixtures::SASH_ROWS,
			"cols": cloth::fixtures::SASH_COLS,
			"frames": cloth::solver::DEFAULT_FRAMES,
			"hz": cloth::solver::DEFAULT_HZ,
			"substeps": cloth::solver::DEFAULT_SUBSTEPS,
			"gapMm": cloth::solver::DEFAULT_GAP_MM,
			"selfGapMm": cloth::solver::DEFAULT_SELF_GAP_MM,
			"cells": cloth::resample::DEFAULT_LOD_CELLS,
			"clearanceMm": cloth::resample::DEFAULT_CLEARANCE_MM,
			"colliderTriangles": cloth::fixtures::TASK_J_COLLIDER_TRIANGLES,
		},
		"gates": {
			"maxHardPinDriftMm": cloth::contact::MAX_HARD_PIN_DRIFT_MM,
			"maxP95WarpStretchPct": cloth::contact::MAX_P95_WARP_STRETCH_PCT,
			"minLodIou": cloth::contact::MIN_LOD_IOU,
			"bodyPenetrations": 0,
			"chairPenetrations": 0,
			"selfCrossings": 0,
		},
		"bench": "bench cloth [--warmups N] [--repetitions N]: times Task J (2,597-vertex 53x49 \
			sash, 20,000-triangle body+chair collider, 13x6 substeps, self-contact, 4 \
			foldArcLength LOD resamples with 8 mm clearance, and contact report; target <= 2 s)",
		"failures": [
			"check-failed (contact-failure): any body penetration, chair penetration, \
			 self-crossing, hard-pin drift > 2 mm, p95 warp stretch > 5%, or LOD IoU < 0.95",
		],
	})
}

fn overview_commands() -> Value {
	json!({
		"describe [TOPIC]": "this text, one operation's fields, `camera`, `bake`, `coverage`, or `cloth`",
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
		"query FOLDER picture|silhouette|difference|turntable PART --camera FILE": "the \
			part as the game draws it, and what it covers in pixels; see `describe camera`",
		"query coverage [--file PNG] [--mode naive|preserved|compare]": "inspect or audit \
			alpha-cutout mip coverage drift against the 3 percentage point gate; see `describe coverage`",
		"bake --out FOLDER [--fixture patch|task-k|card | --high HIGH.glb --low LOW.glb]": "bake \
			cage normal and cosine-weighted AO maps with 6 px gutter padding; see `describe bake`",
		"cloth [--out FOLDER] [--fixture seated|penetrating|self-crossing]": "run Worked Recipe 2 \
			cloth panel, XPBD settle, 4-level foldArcLength resample, and contact audit; see `describe cloth`",
		"bench PARENT EDITED": "time the edit from PARENT to EDITED in fresh processes, \
			with the load average of the host before and after",
		"bench fit": "time a fit and a warp of a made-up subject of 20,000 points in \
			memory, and say how near they came to views that were held out",
		"bench bake": "time Task K: 200,000 to 20,000 triangles, 1024x1024 cage normal and \
			16-ray cosine AO bake with 6 px padding and PNG output",
		"bench cloth": "time Task J: 2,597-vertex 53x49 sash, 20,000-triangle body+chair \
			collider, 13x6 XPBD substeps, self-contact, 4 foldArcLength LODs, and contact report",
		"bench FOLDER PART --camera FILE": "time a picture of a part the same way",
		"reproducibility [--wasm FILE]": "verify pinned digests across 1, 2 and 4 host \
			threads and against Wasm32 in Wasmtime, reporting per-stage SHA-256 hashes, \
			timings and peak memory",
		"serve": "answer requests from standard input until it ends, one JSON object a \
			line: {id, args}. See `serve` below",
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
					 mesh (a revolve, fit or warp step), level (default 0; a fit or a warp has one), material (a material step)}} \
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
		"commands": overview_commands(),
		"serve": {
			"request": "{\"id\": anything, optional, \"args\": the words of a command, such as \
				[\"query\", \"FOLDER\", \"status\"]}",
			"reply": "one line for each request, in order: what the command prints, with the id \
				of the request, or null. A mistake is a reply like any other, and the next \
				request is read",
			"commands": SERVED,
			"maxLineBytes": MAX_LINE,
			"why": "the GPU, the shaders, the models and the pictures drawn lately stay in \
				memory, so a second picture takes a small part of the time of the first. The \
				files of a revision are proved for every request all the same",
			"end": "close standard input. It exits with 0 once every request has its reply",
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
				holds its files and revision.json; FOLDER/cache holds step results; \
				FOLDER/pictures/REVISION holds the pictures asked of it. A folder that holds \
				anything else is refused",
			"integrity": "a cached result carries its digest and is checked when read; a \
				revision that is published again is checked against the digests in its record. \
				Damage fails with invalid-store and the path to move away, and is never published",
			"textures": "revisions share the files of their textures through hard links, so those \
				are read-only. Copy one to edit it",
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
		Some("fit") => Ok(fit()),
		Some("warp") => Ok(warp()),
		Some("texture") => Ok(texture()),
		Some("material") => Ok(material()),
		Some(CAMERA) => camera(),
		Some(BAKE) => Ok(bake_topic()),
		Some(COVERAGE) => Ok(coverage_topic()),
		Some(CLOTH) => Ok(cloth_topic()),
		Some(other) => {
			let topics: Vec<_> = OPERATIONS.iter().copied().chain(EXTRA_TOPICS).collect();
			Err(Failure::new(
				Code::Usage,
				format!("there is no topic `{other}`"),
				"name one of the allowed, or leave it out for the overview",
			)
			.allowed(json!(topics)))
		}
	}
}
