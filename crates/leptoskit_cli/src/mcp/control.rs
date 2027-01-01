//! The device control tools: what they are called, what they take, and how
//! they answer.

use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use base64::Engine as _;
use leptoskit_testing::control;
use leptoskit_testing::control::Document;
use leptoskit_testing::control::Outcome;
use leptoskit_testing::control::Step;
use leptoskit_testing::control::StepOutcome;
use leptoskit_testing::control::Target;
use leptoskit_testing::control::TargetKind;
use serde_json::Value;
use serde_json::json;

use super::runs;
use super::runs::Run;

/// Default maximum pixel length of the longest edge for inline MCP
/// screenshots (0 returns original resolution).
const DEFAULT_SCREENSHOT_MAX_EDGE: u32 = 1568;

/// How many of a document's screenshots a reply shows. All of them are saved.
const SHOWN_SCREENSHOTS: usize = 4;

/// A call's answer, or the run that is working it out.
pub(super) enum Answer {
	Ready(Value),
	Running(Arc<Run>),
}

/// Answers one call, or starts the work it asks for. [`None`] when `name` isn't
/// one of these tools; the error is a JSON-RPC error message.
pub(super) fn call(name: &str, arguments: Value) -> Option<Result<Answer, String>> {
	match name {
		"list_devices" => Some(list_devices(&arguments).map(Answer::Ready)),
		"read_logs" => Some(read_logs(&arguments).map(Answer::Ready)),
		"control" | "snapshot" | "screenshot" => Some(start(name, arguments).map(Answer::Running)),
		_ => None,
	}
}

/// Checks a call's arguments and starts its work on the device.
fn start(name: &str, arguments: Value) -> Result<Arc<Run>, String> {
	let call = format!("{name} {arguments}");

	Ok(match name {
		"snapshot" => {
			let document = snapshot_document(arguments)?;
			runs::start(call, device_key(&document.target), move || {
				run_snapshot(&document).unwrap_or_else(|error| super::failure(&error))
			})
		}
		"screenshot" => {
			let (document, max_edge) = screenshot_document(arguments)?;
			runs::start(call, device_key(&document.target), move || {
				run_screenshot(&document, max_edge).unwrap_or_else(|error| super::failure(&error))
			})
		}
		_ => {
			let document = Document::from_json(arguments).map_err(|error| error.to_string())?;
			let document =
				crate::device::project_runtime(document).map_err(|error| error.to_string())?;
			runs::start(call, device_key(&document.target), move || {
				run(&document)
					.map_or_else(|error| super::failure(&error), |outcome| report(&outcome))
			})
		}
	})
}

/// Names what only one call at a time can drive. Every website call gets a
/// browser of its own.
fn device_key(target: &Target) -> Option<String> {
	(target.kind != TargetKind::Web).then(|| {
		format!(
			"{} {:?} {:?} {:?}",
			target.kind.as_str(),
			target.remote,
			target.device,
			target.endpoint
		)
	})
}

fn run(document: &Document) -> Result<Outcome, String> {
	let remotes = crate::device::config::load_remotes().map_err(|error| error.to_string())?;
	Ok(control::run_with_remotes(document, &remotes))
}

/// What a run did, for a reader: a line for each step, what it read, and the
/// screenshots it took.
fn report(outcome: &Outcome) -> Value {
	let mut text = String::new();
	let mut images = Vec::new();

	for step in &outcome.steps {
		let said = said(step, &mut images);
		let gap = if said.starts_with('\n') { "" } else { " " };
		let _ = writeln!(text, "{}. {}:{gap}{said}", step.index + 1, step.action);
	}

	if outcome.steps.is_empty()
		&& let Some(error) = &outcome.error
	{
		let _ = writeln!(text, "No step ran: {error}");
	} else if !outcome.passed {
		text.push_str("The steps after this one didn't run.\n");
	}

	let mut content = vec![json!({"type": "text", "text": text.trim_end()})];
	content.append(&mut images);
	json!({"content": content, "isError": !outcome.passed})
}

/// What one step has to say, adding its screenshot to `images`.
fn said(step: &StepOutcome, images: &mut Vec<Value>) -> String {
	if let Some(error) = &step.error {
		return format!("failed: {error}");
	}

	let read = step.text();

	let is_picture = step
		.artifact
		.as_ref()
		.is_some_and(|path| path.extension().is_some_and(|kind| kind == "png"));

	let saved = step.artifact.as_deref().map(|path| {
		if is_picture
			&& images.len() < SHOWN_SCREENSHOTS
			&& let Ok(shown) = show(path, DEFAULT_SCREENSHOT_MAX_EDGE, read.as_deref())
		{
			images.push(shown.image);
			return shown.summary;
		}

		format!("saved {}", path.display())
	});

	match (read, saved) {
		(None, None) => "done".to_owned(),
		(None, Some(saved)) => saved,
		(Some(_), Some(saved)) if is_picture => saved,
		// A snapshot's file holds the same text again.
		(Some(read), _) if read.contains('\n') => format!("\n{read}"),
		(Some(read), _) => read,
	}
}

/// A saved screenshot as a reply shows it.
struct Shown {
	image: Value,
	summary: String,
}

/// Reads a screenshot. `place` is where it is in a snapshot's coordinates, where
/// the step says so.
fn show(path: &Path, max_edge: u32, place: Option<&str>) -> Result<Shown, String> {
	let bytes = std::fs::read(path).map_err(|error| error.to_string())?;
	let scaled = scale_screenshot_png(&bytes, max_edge)?;
	let encoded = base64::engine::general_purpose::STANDARD.encode(&scaled.png_bytes);
	let is_scaled = scaled.scale_x > 1.0;
	let factors = format!(
		"multiply x by {:.4} and y by {:.4}",
		scaled.scale_x, scaled.scale_y
	);
	let coordinates = match place {
		None => format!("{factors} to get device pixels"),
		Some(place) if is_scaled => format!("first {factors}; then the picture {place}"),
		Some(place) => format!("the picture {place}"),
	};

	Ok(Shown {
		image: json!({"type": "image", "data": encoded, "mimeType": "image/png"}),
		summary: format!(
			"{}\noriginal: {}x{} returned: {}x{} scale_x: {:.4} scale_y: {:.4} ({coordinates})",
			path.display(),
			scaled.original_width,
			scaled.original_height,
			scaled.returned_width,
			scaled.returned_height,
			scaled.scale_x,
			scaled.scale_y,
		),
	})
}

/// The document a `screenshot` call stands for, and how large to show it.
fn screenshot_document(mut arguments: Value) -> Result<(Document, u32), String> {
	// `label` and `max_edge` are tool options rather than target fields, so
	// lift them out before parsing the target.
	let mut take = |name: &str| {
		arguments
			.as_object_mut()
			.and_then(|fields| fields.remove(name))
	};
	let label = match take("label") {
		None | Some(Value::Null) => "screenshot".to_owned(),
		Some(Value::String(label)) => label,
		Some(_) => return Err("screenshot `label` must be a string".to_owned()),
	};
	let max_edge = match take("max_edge") {
		None | Some(Value::Null) => DEFAULT_SCREENSHOT_MAX_EDGE,
		Some(value) => value
			.as_u64()
			.and_then(|n| u32::try_from(n).ok())
			.ok_or_else(|| "screenshot `max_edge` must be a non-negative integer".to_owned())?,
	};
	let target = control::target_from_json(arguments).map_err(|error| error.to_string())?;

	let whole_device = target.application.is_none()
		&& matches!(target.kind, TargetKind::IosSimulator | TargetKind::Android);
	let step = if whole_device {
		Step::DeviceScreenshot { label }
	} else {
		Step::Screenshot { label }
	};
	let document = Document {
		schema_version: control::SCHEMA_VERSION,
		target,
		steps: vec![step],
	};
	Ok((document, max_edge))
}

fn run_screenshot(document: &Document, max_edge: u32) -> Result<Value, String> {
	let outcome = run(document)?;

	let Some((step, path)) = outcome
		.steps
		.first()
		.and_then(|step| Some((step, step.artifact.as_deref()?)))
	else {
		return Ok(report(&outcome));
	};
	let shown = show(path, max_edge, step.text().as_deref())?;

	Ok(json!({
		"content": [shown.image, {"type": "text", "text": shown.summary}],
		"isError": !outcome.passed,
	}))
}

/// Inline screenshot bytes paired with original/returned dimensions and
/// per-axis device-pixel scale factors.
#[derive(Debug, Clone)]
struct ScaledScreenshot {
	png_bytes: Vec<u8>,
	original_width: u32,
	original_height: u32,
	returned_width: u32,
	returned_height: u32,
	scale_x: f64,
	scale_y: f64,
}

/// Scales `bytes` so the longest edge is at most `max_edge` pixels (`0` keeps
/// the original image; smaller images are never upscaled).
fn scale_screenshot_png(bytes: &[u8], max_edge: u32) -> Result<ScaledScreenshot, String> {
	use image::GenericImageView as _;

	let decoded = image::load_from_memory_with_format(bytes, image::ImageFormat::Png)
		.map_err(|error| format!("decoding screenshot png: {error}"))?;
	let (original_width, original_height) = decoded.dimensions();
	let longest = original_width.max(original_height);

	if max_edge == 0 || longest <= max_edge {
		return Ok(ScaledScreenshot {
			png_bytes: bytes.to_vec(),
			original_width,
			original_height,
			returned_width: original_width,
			returned_height: original_height,
			scale_x: 1.0,
			scale_y: 1.0,
		});
	}

	let resized = decoded.resize(max_edge, max_edge, image::imageops::FilterType::Triangle);
	let (returned_width, returned_height) = resized.dimensions();
	let scale_x = f64::from(original_width) / f64::from(returned_width.max(1));
	let scale_y = f64::from(original_height) / f64::from(returned_height.max(1));

	let mut png_bytes = Vec::new();
	resized
		.write_to(
			&mut std::io::Cursor::new(&mut png_bytes),
			image::ImageFormat::Png,
		)
		.map_err(|error| format!("encoding scaled screenshot png: {error}"))?;

	Ok(ScaledScreenshot {
		png_bytes,
		original_width,
		original_height,
		returned_width,
		returned_height,
		scale_x,
		scale_y,
	})
}

/// The document a `snapshot` call stands for.
fn snapshot_document(mut arguments: Value) -> Result<Document, String> {
	let interactive = match arguments
		.as_object_mut()
		.and_then(|fields| fields.remove("interactive"))
	{
		None | Some(Value::Null) => false,
		Some(Value::Bool(flag)) => flag,

		Some(_) => return Err("snapshot `interactive` must be a boolean".to_owned()),
	};

	let depth = match arguments
		.as_object_mut()
		.and_then(|fields| fields.remove("depth"))
	{
		None | Some(Value::Null) => None,

		Some(value) => Some(
			value
				.as_u64()
				.and_then(|n| u32::try_from(n).ok())
				.ok_or_else(|| "snapshot `depth` must be a non-negative integer".to_owned())?,
		),
	};

	let unchanged_since = match arguments
		.as_object_mut()
		.and_then(|fields| fields.remove("unchanged_since"))
	{
		None | Some(Value::Null) => None,
		Some(Value::String(hash)) => Some(hash),

		Some(_) => return Err("snapshot `unchanged_since` must be a string".to_owned()),
	};

	let driver = match arguments
		.as_object_mut()
		.and_then(|fields| fields.remove("driver"))
	{
		None | Some(Value::Null) => false,
		Some(Value::Bool(flag)) => flag,

		Some(_) => return Err("snapshot `driver` must be a boolean".to_owned()),
	};

	let target = control::target_from_json(arguments).map_err(|error| error.to_string())?;
	Ok(Document {
		schema_version: control::SCHEMA_VERSION,
		target,
		steps: vec![Step::Snapshot {
			interactive,
			depth,
			unchanged_since,
			driver,
		}],
	})
}

/// The snapshot's text alone, since that is all there is to say.
fn run_snapshot(document: &Document) -> Result<Value, String> {
	let outcome = run(document)?;

	Ok(
		match outcome.steps.first().and_then(|step| step.value.as_ref()) {
			Some(Value::String(text)) if outcome.passed => super::text_result(text),
			_ => report(&outcome),
		},
	)
}

/// Lists local and/or configured remote devices.
fn list_devices(arguments: &Value) -> Result<Value, String> {
	let local = match arguments.get("local") {
		None | Some(Value::Null) => false,
		Some(Value::Bool(flag)) => *flag,
		Some(_) => return Err("list_devices `local` must be a boolean".to_owned()),
	};

	let remotes: Vec<String> = match arguments.get("remotes") {
		None | Some(Value::Null) => Vec::new(),
		Some(Value::Array(items)) => items
			.iter()
			.map(|item| {
				item.as_str()
					.map(str::to_owned)
					.ok_or_else(|| "list_devices `remotes` entries must be strings".to_owned())
			})
			.collect::<Result<Vec<_>, _>>()?,
		Some(_) => return Err("list_devices `remotes` must be an array of strings".to_owned()),
	};

	if local && !remotes.is_empty() {
		return Err("list_devices cannot combine `local: true` with `remotes`".to_owned());
	}

	let inventory =
		crate::device::list_inventory(local, &remotes).map_err(|error| error.to_string())?;
	Ok(super::text_result(
		&serde_json::to_string_pretty(&inventory).unwrap(),
	))
}

/// Recent device logs, as one control step.
fn read_logs(arguments: &Value) -> Result<Value, String> {
	let kind = arguments
		.get("kind")
		.and_then(Value::as_str)
		.ok_or("read_logs needs kind")?;
	let device = arguments
		.get("device")
		.and_then(Value::as_str)
		.filter(|device| !device.trim().is_empty())
		.ok_or("read_logs needs device")?
		.to_owned();

	let remote = match arguments.get("remote") {
		None | Some(Value::Null) => None,
		Some(Value::String(name)) => {
			control::remote::validate_name(name).map_err(|error| error.to_string())?;
			Some(name.clone())
		}
		Some(_) => return Err("read_logs `remote` must be a string".to_owned()),
	};

	let kind = match kind {
		"android" => TargetKind::Android,
		"ios_simulator" => TargetKind::IosSimulator,
		other => return Err(format!("read_logs does not read {other:?} logs")),
	};

	let tail = arguments.get("tail").and_then(Value::as_u64);
	let document = Document {
		schema_version: control::SCHEMA_VERSION,
		target: Target {
			kind,
			device: Some(device),
			remote,
			application: None,
			url: None,
			browser: None,
			endpoint: None,
			capabilities: std::collections::BTreeMap::new(),
			headless: true,
			startup_seconds: 30,
			command_seconds: 30,
			wait_seconds: 15,
			artifacts: std::path::PathBuf::from("target/leptoskit-control"),
		},
		steps: vec![Step::Logs {
			tail,
			minutes: None,
		}],
	};
	run(&document).map(|outcome| report(&outcome))
}

/// The tools, with the control document's own schema on `control`.
pub(super) fn tools() -> Value {
	json!([
		{
			"name": "list_devices",
			"description": "Lists everything attached right now, locally and on configured \
				remote machines: iOS simulators and devices, Android devices and emulators, \
				installed AVDs, desktops, and local browsers with drivers installed. Pass \
				`local: true` to skip remotes, or `remotes: [\"name\", ...]` to query only those \
				configured remotes alongside local devices. Every entry's id and optional \
				remote are what a control document's target.device and target.remote use.",
			"inputSchema": {
				"type": "object",
				"properties": {
					"local": {
						"type": "boolean",
						"description": "When true, list local devices only and skip configured remotes.",
					},
					"remotes": {
						"type": "array",
						"items": {"type": "string"},
						"description": "Limit remote discovery to these configured remote names (in addition to local devices).",
					},
				},
				"additionalProperties": false,
			},
		},
		{
			"name": "control",
			"description": "Controls any app on an iPhone, iPad, Android device, simulator, \
				emulator, Mac, Windows or Linux desktop, or a website: runs `steps` in order \
				against one `target`. Steps tap, double-tap, hold, enter text, set pickers and sliders, press \
				keys, scroll (also until a text shows up), go back, rotate, swipe, drag things \
				elsewhere (in a list to `{\"after\": \"@e7\"}`), list and open apps, open URLs, switch \
				light and dark, take screenshots, boot simulators and emulators, and read logs. On a \
				Mac, `open_app` or `target.application` says which app, and steps that name none \
				are for the one used last; `hold` is a right click, `enter_text` picks \
				from pop-up menus, and a menu's item is tapped after the menu. An \
				element is named by its text, or by a ref from the last snapshot, which stays valid \
				in later calls. For example: `{\"target\": \
				{\"kind\": \"ios_simulator\", \"device\": \"<id from list_devices>\"}, \"steps\": \
				[{\"action\": \"open_app\", \"identifier\": \"Settings\"}, {\"action\": \"tap\", \
				\"locator\": \"General\"}, {\"action\": \"snapshot\"}]}`, and then `{\"action\": \"tap\", \
				\"locator\": \"@e7\"}`. End each call with a `snapshot` to see what the steps did: it \
				waits until the screen is at rest, so there is no need for `wait` steps, or for a \
				snapshot at the start. Steps stop at the first failure, and the reply says what \
				each one did. iOS, macOS, and Windows need a running Appium server; without one \
				the reply says how to start it. target.remote is a configured machine's name, \
				never a URL.",
			"inputSchema": document_schema_value(),
		},
		{
			"name": "snapshot",
			"description": "Reads a compact accessibility tree of what is on screen with short \
				refs (`@e1`, `@e2`, ...) for actionable elements. Later `control` steps take a \
				ref as their locator, as in `{\"action\": \"tap\", \"locator\": \"@e1\"}`. On Android \
				this reads directly via `adb` with no Appium session unless `driver: true` is \
				set; on iOS and macOS it reads through the driver session. Pass `interactive`, \
				`depth`, or `unchanged_since` to narrow or poll the snapshot.",
			"inputSchema": snapshot_input_schema(),
		},
		{
			"name": "screenshot",
			"description": "Captures one screenshot and returns it as image content, with the \
				saved full-resolution path, original size, returned size, and coordinate scale \
				factor. On a Mac it shows only the app, and says what to add to x and y for \
				`tap_point`. The inline image is scaled so its longest edge is at most `max_edge` \
				pixels (default 1568; 0 keeps original resolution; small images are never \
				upscaled). The target fields are the control document's (including optional \
				`remote` for a configured remote machine); without an application this captures \
				the whole device screen.",
			"inputSchema": screenshot_input_schema(),
		},
		{
			"name": "read_logs",
			"description": "Reads recent system logs from an Android device or an iOS simulator \
				(locally or on a configured remote machine). `kind` is android or \
				ios_simulator, `device` is the adb serial or simulator UDID, `remote` is an \
				optional configured remote name (never a URL), and `tail` is how many lines to \
				keep (500 when omitted).",
			"inputSchema": {
				"type": "object",
				"properties": {
					"kind": {"type": "string", "enum": ["android", "ios_simulator"]},
					"device": {"type": "string"},
					"remote": {
						"type": "string",
						"description": "Configured remote machine name; omit for local devices.",
					},
					"tail": {"type": "integer", "minimum": 1},
				},
				"required": ["kind", "device"],
				"additionalProperties": false,
			},
		},
	])
}

/// The screenshot tool's arguments: the control target, plus `label` and
/// `max_edge`.
///
/// The target in the document schema is a `$ref`. Copying that ref alone
/// leaves `#/$defs/Target` with nothing to point at, and a client that
/// resolves the tool schema rejects the call.
fn screenshot_input_schema() -> Value {
	let document = document_schema_value();
	let defs = document.get("$defs").cloned().unwrap_or_else(|| json!({}));
	let mut schema = defs
		.get("Target")
		.cloned()
		.unwrap_or_else(|| json!({"type": "object"}));

	if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
		properties.insert(
			"label".to_owned(),
			json!({
				"type": "string",
				"description": "Names the saved screenshot.",
			}),
		);
		properties.insert(
			"max_edge".to_owned(),
			json!({
				"type": "integer",
				"minimum": 0,
				"default": DEFAULT_SCREENSHOT_MAX_EDGE,
				"description": "Maximum longest-edge pixels for the inline image (default 1568; 0 keeps original size; never upscales). The saved artifact on disk stays full resolution.",
			}),
		);
	}

	with_used_definitions(schema, &defs)
}

/// The snapshot tool's arguments: the control target, plus the `snapshot`
/// step's options.
fn snapshot_input_schema() -> Value {
	let document = document_schema_value();
	let defs = document.get("$defs").cloned().unwrap_or_else(|| json!({}));
	let mut schema = defs
		.get("Target")
		.cloned()
		.unwrap_or_else(|| json!({"type": "object"}));

	if let Some(properties) = schema.get_mut("properties").and_then(Value::as_object_mut) {
		properties.insert(
			"interactive".to_owned(),
			json!({
				"type": "boolean",
				"default": false,
				"description": "When true, print only actionable elements.",
			}),
		);
		properties.insert(
			"depth".to_owned(),
			json!({
				"type": "integer",
				"minimum": 0,
				"description": "Optional maximum kept tree depth.",
			}),
		);
		properties.insert(
			"unchanged_since".to_owned(),
			json!({
				"type": "string",
				"description": "Hash from a previous snapshot; returns `unchanged hash=<hex>` with no artifact when equal.",
			}),
		);
		properties.insert(
			"driver".to_owned(),
			json!({
				"type": "boolean",
				"default": false,
				"description": "On Android, read through an Appium driver session instead of `adb`.",
			}),
		);
	}

	with_used_definitions(schema, &defs)
}

/// Adds to `schema` the definitions it points at, and those they point at. The
/// steps of the whole document stay out, since every client pays for them on
/// every request.
fn with_used_definitions(mut schema: Value, all: &Value) -> Value {
	fn names(value: &Value, found: &mut Vec<String>) {
		match value {
			Value::Object(fields) => {
				if let Some(name) = fields
					.get("$ref")
					.and_then(Value::as_str)
					.and_then(|path| path.strip_prefix("#/$defs/"))
				{
					found.push(name.to_owned());
				}
				fields.values().for_each(|value| names(value, found));
			}
			Value::Array(items) => items.iter().for_each(|value| names(value, found)),
			_ => {}
		}
	}

	let mut used = serde_json::Map::new();
	let mut open = Vec::new();
	names(&schema, &mut open);

	while let Some(name) = open.pop() {
		if used.contains_key(&name) {
			continue;
		}
		if let Some(definition) = all.get(&name) {
			names(definition, &mut open);
			used.insert(name, definition.clone());
		}
	}

	schema["$defs"] = used.into();
	schema
}

/// The published control document schema, as plain JSON.
fn document_schema_value() -> Value {
	serde_json::to_value(control::document_schema(
		"https://leptoskit.dev/schemas/control.schema.json",
	))
	.expect("schemas serialize")
}

#[cfg(test)]
mod tests {
	use super::*;

	fn outcome(passed: bool, steps: Vec<StepOutcome>, error: Option<&str>) -> Outcome {
		Outcome {
			schema_version: control::SCHEMA_VERSION,
			passed,
			target: control::target_from_json(json!({"kind": "android", "device": "one"})).unwrap(),
			steps,
			artifacts: None,
			error: error.map(str::to_owned),
		}
	}

	fn step(index: usize, action: &'static str, value: Option<Value>) -> StepOutcome {
		StepOutcome {
			index,
			action,
			status: "ok",
			value,
			artifact: None,
			error: None,
		}
	}

	fn text(answer: &Value) -> &str {
		answer["content"][0]["text"].as_str().unwrap()
	}

	#[test]
	fn a_report_reads_like_a_list_of_what_happened() {
		let screen = "hash=ab12\n@e1 button \"Save\"\n";
		let done = report(&outcome(
			true,
			vec![
				step(0, "tap", None),
				step(1, "alert_text", Some(json!("Delete?"))),
				step(2, "native_command", Some(json!({"level": 1}))),
				step(3, "snapshot", Some(json!(screen))),
			],
			None,
		));
		assert_eq!(
			text(&done),
			"1. tap: done\n2. alert_text: Delete?\n3. native_command: {\"level\":1}\n4. snapshot:\
			 \nhash=ab12\n@e1 button \"Save\""
		);
		assert_eq!(done["isError"], false);
	}

	#[test]
	fn a_report_says_where_the_steps_stopped() {
		let mut failed = step(1, "tap", None);
		failed.error = Some("nothing says \"Sve\"".to_owned());
		let stopped = report(&outcome(
			false,
			vec![step(0, "back", None), failed],
			Some("nothing says \"Sve\""),
		));
		assert_eq!(
			text(&stopped),
			"1. back: done\n2. tap: failed: nothing says \"Sve\"\nThe steps after this one didn't run."
		);
		assert_eq!(stopped["isError"], true);

		let refused = report(&outcome(false, Vec::new(), Some("no such remote")));
		assert_eq!(text(&refused), "No step ran: no such remote");
	}

	#[test]
	fn a_report_shows_only_so_many_screenshots() {
		let directory = tempfile::tempdir().unwrap();
		let path = directory.path().join("shot.png");
		image::RgbImage::new(2, 1).save(&path).unwrap();
		let steps = (0..=SHOWN_SCREENSHOTS)
			.map(|index| {
				let mut step = step(index, "screenshot", None);
				step.artifact = Some(path.clone());
				step
			})
			.collect();

		let shown = report(&outcome(true, steps, None));
		assert_eq!(
			shown["content"].as_array().unwrap().len(),
			1 + SHOWN_SCREENSHOTS
		);
		assert!(text(&shown).ends_with(&format!("saved {}", path.display())));
	}

	#[test]
	fn screenshot_scaling_resizes_tall_phone_keeps_small_and_respects_zero() {
		fn solid_png(width: u32, height: u32) -> Vec<u8> {
			let img = image::RgbImage::from_pixel(width, height, image::Rgb([12, 34, 56]));
			let mut out = Vec::new();
			image::DynamicImage::ImageRgb8(img)
				.write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
				.unwrap();
			out
		}

		// Tall phone screenshot (1200x2670) scales longest edge to 1568 and
		// reports exact per-axis factors from the actual returned dimensions.
		let tall_bytes = solid_png(1200, 2670);
		let tall = scale_screenshot_png(&tall_bytes, DEFAULT_SCREENSHOT_MAX_EDGE).unwrap();
		assert_eq!((tall.original_width, tall.original_height), (1200, 2670));
		assert_eq!(tall.returned_height, 1568);
		assert!(
			(704..=706).contains(&tall.returned_width),
			"width={}",
			tall.returned_width
		);
		let expected_x = 1200.0 / f64::from(tall.returned_width);
		let expected_y = 2670.0 / f64::from(tall.returned_height);
		assert!((tall.scale_x - expected_x).abs() < 1e-9);

		assert!((tall.scale_y - expected_y).abs() < 1e-9);
		assert!(
			(tall.scale_x - tall.scale_y).abs() > 1e-4,
			"expected distinct rounded per-axis factors: x={} y={}",
			tall.scale_x,
			tall.scale_y
		);
		let decoded = image::load_from_memory(&tall.png_bytes).unwrap();
		assert_eq!(
			image::GenericImageView::dimensions(&decoded),
			(tall.returned_width, tall.returned_height)
		);

		// Extreme aspect ratio (3x10000) rounds width to 1 while height scales
		// to 1568, yielding very different x and y factors.
		let skinny_bytes = solid_png(3, 10_000);
		let skinny = scale_screenshot_png(&skinny_bytes, DEFAULT_SCREENSHOT_MAX_EDGE).unwrap();
		assert_eq!((skinny.original_width, skinny.original_height), (3, 10_000));
		assert_eq!((skinny.returned_width, skinny.returned_height), (1, 1568));
		assert!((skinny.scale_x - 3.0).abs() < 1e-9);
		assert!((skinny.scale_y - (10_000.0 / 1568.0)).abs() < 1e-9);

		// Small image (400x600) is never upscaled.
		let small_bytes = solid_png(400, 600);
		let small = scale_screenshot_png(&small_bytes, DEFAULT_SCREENSHOT_MAX_EDGE).unwrap();
		assert_eq!((small.original_width, small.original_height), (400, 600));
		assert_eq!((small.returned_width, small.returned_height), (400, 600));
		assert!((small.scale_x - 1.0).abs() < 1e-9);
		assert!((small.scale_y - 1.0).abs() < 1e-9);
		assert_eq!(small.png_bytes, small_bytes);

		// max_edge: 0 returns original resolution untouched.
		let original = scale_screenshot_png(&tall_bytes, 0).unwrap();
		assert_eq!(
			(original.returned_width, original.returned_height),
			(1200, 2670)
		);
		assert!((original.scale_x - 1.0).abs() < 1e-9);
		assert!((original.scale_y - 1.0).abs() < 1e-9);
		assert_eq!(original.png_bytes, tall_bytes);
	}
}
