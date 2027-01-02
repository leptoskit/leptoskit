//! Questions about a published revision that need a picture of it. Each is answered
//! in numbers an agent can act on without opening the file it also writes.
use crate::{
	camera::Camera,
	digest::sha256,
	evaluate::{Part, Revision},
	failure::{Code, Failure, Result},
	store::Store,
	studio::{self, Frame, Pass, Silhouette, Stage, Studio},
};
use glam::DVec3;
use serde_json::{Value, json};
use std::{
	path::Path,
	time::{Duration, Instant},
};

/// Views in one turntable.
pub const VIEWS: [usize; 2] = [2, 36];
/// Pixels along either side of a turntable's sheet.
pub const SHEET_SIDE: u32 = 8192;
/// A channel must differ by more than this many 255ths to count as changed.
pub const THRESHOLD: u8 = 8;
const DIGEST_CHARS: usize = 16;

/// What every picture question names: a part of a revision, a camera and a surface.
pub struct Subject<'a> {
	pub store: &'a Store,
	pub record: &'a Revision,
	pub part: &'a str,
	pub camera: &'a Path,
	/// Draw the geometry as plain clay, without its material and textures.
	pub clay: bool,
}

/// The one part a name stands for. A picture shows one file.
fn one<'a>(record: &'a Revision, wanted: &str) -> Result<&'a Part> {
	let matches: Vec<_> = record
		.outputs
		.iter()
		.filter(|part| part.node == wanted || part.file == wanted)
		.collect();

	match matches.as_slice() {
		[part] => Ok(part),
		[] => Err(Failure::new(
			Code::UnknownPart,
			format!("no part is named `{wanted}`"),
			"name one file from the allowed",
		)
		.allowed(json!(
			record.outputs.iter().map(|p| &p.file).collect::<Vec<_>>()
		))),
		several => Err(Failure::new(
			Code::UnknownPart,
			format!(
				"`{wanted}` names {} files, and a picture shows one",
				several.len()
			),
			"name one file from the allowed",
		)
		.allowed(json!(several.iter().map(|p| &p.file).collect::<Vec<_>>()))),
	}
}

// What names a camera: the start of the digest of its file with every default written out.
fn mark(camera: &Camera) -> String {
	let mut mark = sha256(camera.to_value().to_string().as_bytes());
	mark.truncate(DIGEST_CHARS);
	mark
}

fn stem(part: &Part) -> &str {
	part.file
		.rsplit_once('.')
		.map_or(&part.file, |(stem, _)| stem)
}

impl Subject<'_> {
	fn surface(&self) -> &'static str {
		if self.clay { "clay" } else { "game" }
	}

	/// The start of every file name this subject writes. No part and no camera has an `@` in
	/// its name, and no camera a dot, so one file name never stands for two pictures.
	pub fn name(&self, part: &Part, camera: &Camera) -> String {
		let clay = if self.clay { ".clay" } else { "" };
		format!("{}@{}{clay}", stem(part), camera.name)
	}

	/// Fails unless the revision still holds what it published. A picture of files
	/// that changed on disk would show what no recipe made, so this comes before
	/// anything is drawn.
	fn proved(&self, record: &Revision) -> Result<()> {
		for (file, digest) in record.files() {
			self.store.verify(&record.id, file, digest)?;
		}

		Ok(())
	}

	/// The one part the subject names, in a revision that is proved.
	fn part(&self) -> Result<&Part> {
		let part = one(self.record, self.part)?;
		self.proved(self.record)?;
		Ok(part)
	}

	fn stage(&self, studio: &Studio, record: &Revision, part: &Part) -> Result<Stage> {
		self.stage_as(studio, record, part, self.clay)
	}

	// An outline needs no more than the clay, whatever surface the question is about.
	fn outline(&self, studio: &Studio, part: &Part) -> Result<Stage> {
		self.stage_as(studio, self.record, part, true)
	}

	fn stage_as(
		&self,
		studio: &Studio,
		record: &Revision,
		part: &Part,
		clay: bool,
	) -> Result<Stage> {
		let folder = self.store.folder(&record.id);
		let model = studio::model(&folder, &part.file, clay)?;
		studio.stage(model, part.measured.bounds_m)
	}

	/// The fields every answer starts with.
	fn heading(&self, studio: &Studio, part: &Part, camera: &Camera) -> Value {
		json!({
			"revision": self.record.id,
			"part": {"file": part.file, "node": part.node, "level": part.level},
			"camera": {"name": camera.name, "sha256": mark(camera), "file": self.camera},
			"surface": self.surface(),
			"renderer": studio.adapter(),
		})
	}

	fn save(&self, revision: &str, name: &str, frame: &Frame) -> Result<Value> {
		let (png, rgba_sha256) = rayon::join(|| frame.png(), || frame.sha256());
		let written = Written {
			png: &png?,
			rgba_sha256,
			size: [frame.width, frame.height],
		};
		self.write(revision, name, &written)
	}

	fn write(&self, revision: &str, name: &str, written: &Written) -> Result<Value> {
		let saved = self
			.store
			.lock()?
			.save_picture(revision, name, written.png)?;
		Ok(json!({
			"file": saved.file,
			"width": written.size[0],
			"height": written.size[1],
			"rgbaSha256": written.rgba_sha256,
			"bytes": saved.bytes,
		}))
	}
}

/// A frame as it goes to disk: the file's bytes, and what names the pixels in it.
struct Written<'a> {
	png: &'a [u8],
	rgba_sha256: String,
	size: [u32; 2],
}

/// Refuses a view that shows nothing of the part, with a camera that would.
fn in_view(camera: &Camera, part: &Part, seen: bool) -> Result<()> {
	if seen {
		return Ok(());
	}

	let [lower, upper] = part
		.measured
		.bounds_m
		.map(|corner| DVec3::from(corner.map(f64::from)));
	let aimed = camera.aimed((lower + upper) / 2., (upper - lower).length() / 2.);
	Err(Failure::new(
		Code::OutOfView,
		format!(
			"`{}` covers no pixel from camera `{}`",
			part.file, camera.name
		),
		format!(
			"aim at it: set `targetM` to {:?} and `eyeM` to {:?}. If it is in front of the \
			 eye already, its surface faces away: put the eye on the other side",
			aimed.target_m, aimed.eye_m
		),
	)
	.field("eyeM")
	.measured(json!({"coveredPixels": 0}))
	.allowed(json!({"boundsM": part.measured.bounds_m})))
}

/// One picture, and what the model covers in it.
pub fn picture(subject: &Subject) -> Result<Value> {
	let camera = Camera::load(subject.camera)?;
	let part = subject.part()?;
	let studio = Studio::open()?;
	let mut stage = subject.stage(&studio, subject.record, part)?;
	let silhouette = stage.draw(&camera, Pass::Mask)?.silhouette();
	in_view(&camera, part, silhouette.box_px.is_some())?;
	let frame = stage.draw(&camera, Pass::Picture)?;
	let name = format!("{}.png", subject.name(part, &camera));
	let mut answer = subject.heading(&studio, part, &camera);
	answer["picture"] = subject.save(&subject.record.id, &name, &frame)?;
	answer["silhouette"] = json!(silhouette);
	Ok(answer)
}

/// What the model covers from a camera, without a picture of it.
pub fn silhouette(subject: &Subject) -> Result<Value> {
	let camera = Camera::load(subject.camera)?;
	let part = subject.part()?;
	let studio = Studio::open()?;
	let mut stage = subject.outline(&studio, part)?;
	let silhouette = stage.draw(&camera, Pass::Mask)?.silhouette();
	in_view(&camera, part, silhouette.box_px.is_some())?;
	let mut answer = subject.heading(&studio, part, &camera);
	answer["size"] = json!(camera.size);
	answer["silhouette"] = json!(silhouette);
	Ok(answer)
}

/// The same part from the same camera in two revisions, and how far apart they are.
pub fn difference(subject: &Subject, from: &Revision, threshold: u8) -> Result<Value> {
	let camera = Camera::load(subject.camera)?;
	let part = subject.part()?;
	let earlier = from
		.outputs
		.iter()
		.find(|old| old.file == part.file)
		.ok_or_else(|| {
			Failure::new(
				Code::UnknownPart,
				format!("revision {} publishes no `{}`", from.id, part.file),
				"compare a file that both revisions publish, from the allowed",
			)
			.allowed(json!(
				from.outputs.iter().map(|p| &p.file).collect::<Vec<_>>()
			))
		})?;
	subject.proved(from)?;
	let studio = Studio::open()?;
	let name = subject.name(part, &camera);
	let shoot = |record: &Revision, part: &Part| -> Result<(Frame, Value, Silhouette)> {
		let mut stage = subject.stage(&studio, record, part)?;
		let silhouette = stage.draw(&camera, Pass::Mask)?.silhouette();
		let frame = stage.draw(&camera, Pass::Picture)?;
		let saved = subject.save(&record.id, &format!("{name}.png"), &frame)?;
		Ok((frame, saved, silhouette))
	};
	let (before, before_saved, before_covers) = shoot(from, earlier)?;
	let (after, after_saved, after_covers) = shoot(subject.record, part)?;
	// Two pictures of nothing are equal, and say nothing about the part.
	let seen = before_covers.box_px.is_some() || after_covers.box_px.is_some();
	in_view(&camera, part, seen)?;
	let (apart, drawn, gain) = before.compare(&after, threshold);
	let file = format!("{name}.difference-{}.png", from.id);
	let mut answer = subject.heading(&studio, part, &camera);
	answer["from"] = json!(from.id);
	answer["to"] = json!(subject.record.id);
	answer["identical"] = json!(apart.max == 0);
	answer["difference"] = json!(apart);
	answer["pictures"] = json!({
		"from": before_saved,
		"to": after_saved,
		"difference": subject.save(&subject.record.id, &file, &drawn)?,
		"differenceGain": gain,
	});
	answer["silhouettes"] = json!({"from": before_covers, "to": after_covers});
	Ok(answer)
}

/// The model from `views` eyes in a circle about the target, and one sheet of them all.
pub fn turntable(subject: &Subject, views: usize) -> Result<Value> {
	let camera = Camera::load(subject.camera)?;
	let part = subject.part()?;

	if !(VIEWS[0]..=VIEWS[1]).contains(&views) {
		return Err(Failure::new(
			Code::Usage,
			format!("a turntable of {views} views cannot be drawn"),
			format!("set `--views` between {} and {}", VIEWS[0], VIEWS[1]),
		)
		.measured(json!(views))
		.allowed(json!(VIEWS)));
	}

	let columns = (views as f64).sqrt().ceil() as u32;
	let rows = (views as u32).div_ceil(columns);
	let sheet = [camera.size[0] * columns, camera.size[1] * rows];

	if sheet.iter().any(|&side| side > SHEET_SIDE) {
		return Err(Failure::new(
			Code::LimitExceeded,
			format!(
				"the sheet of {views} views would be {} by {} pixels",
				sheet[0], sheet[1]
			),
			format!(
				"lower `size` to {} or less, or ask for fewer views",
				SHEET_SIDE / columns.max(rows)
			),
		)
		.field("size")
		.measured(json!(sheet))
		.allowed(json!([SHEET_SIDE, SHEET_SIDE])));
	}

	let studio = Studio::open()?;
	let mut stage = subject.stage(&studio, subject.record, part)?;
	let name = subject.name(part, &camera);
	let (mut frames, mut listed) = (Vec::new(), Vec::new());
	let mut seen = false;

	for index in 0..views {
		let degrees = 360. * index as f64 / views as f64;
		let turned = camera.turned(degrees);
		let silhouette = stage.draw(&turned, Pass::Mask)?.silhouette();
		let frame = stage.draw(&turned, Pass::Picture)?;
		let file = format!("{name}.turn-{:02}-of-{views:02}.png", index + 1);
		seen |= silhouette.box_px.is_some();
		listed.push(json!({
			"view": index + 1,
			"turnDeg": degrees,
			"eyeM": turned.eye_m,
			"lightDirection": turned.light.direction,
			"picture": subject.save(&subject.record.id, &file, &frame)?,
			"silhouette": silhouette,
		}));
		frames.push(frame);
	}

	in_view(&camera, part, seen)?;

	let file = format!("{name}.turn-{views:02}.sheet.png");
	let mut answer = subject.heading(&studio, part, &camera);
	answer["views"] = json!(listed);
	answer["sheet"] = json!({
		"picture": subject.save(&subject.record.id, &file, &Frame::sheet(&frames, columns))?,
		"columns": columns,
		"rows": rows,
		"order": "left to right, then top to bottom",
	});
	Ok(answer)
}

/// What one picture of a resident part spends its time on, in order: reading the
/// camera and drawing with the pixels read back, encoding the PNG while the digest of
/// the pixels is taken, and writing the file.
pub const STEPS: [&str; 3] = ["drawAndReadBack", "encodePngAndDigest", "write"];

/// A part that stays on its stage, for many pictures from one process.
pub struct Resident<'a> {
	subject: &'a Subject<'a>,
	part: &'a Part,
	studio: Studio,
	stage: Stage,
}

impl<'a> Resident<'a> {
	pub fn open(subject: &'a Subject<'a>) -> Result<Self> {
		let part = subject.part()?;
		let studio = Studio::open()?;
		let stage = subject.stage(&studio, subject.record, part)?;
		Ok(Self {
			subject,
			part,
			studio,
			stage,
		})
	}

	pub const fn part(&self) -> &Part {
		self.part
	}

	pub fn renderer(&self) -> Value {
		self.studio.adapter()
	}

	/// One request, from the camera file to the PNG in the store, and how long each
	/// of its [`STEPS`] took.
	pub fn shoot(&mut self) -> Result<(Value, [Duration; STEPS.len()])> {
		let mut last = Instant::now();
		let mut lap = || {
			let now = Instant::now();
			now.duration_since(std::mem::replace(&mut last, now))
		};
		let camera = Camera::load(self.subject.camera)?;
		let frame = self.stage.draw(&camera, Pass::Picture)?;
		let draw = lap();
		let (png, rgba_sha256) = rayon::join(|| frame.png(), || frame.sha256());
		let encode = lap();
		let written = Written {
			png: &png?,
			rgba_sha256,
			size: [frame.width, frame.height],
		};
		let name = format!("{}.png", self.subject.name(self.part, &camera));
		let saved = self
			.subject
			.write(&self.subject.record.id, &name, &written)?;
		Ok((saved, [draw, encode, lap()]))
	}
}
