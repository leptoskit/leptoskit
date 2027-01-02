//! What a process keeps between questions, so that the next one finds the GPU open, the
//! shaders compiled, the models loaded and what it asks for perhaps drawn already.
//!
//! Everything kept goes by what decides it: the digests of the files that were published,
//! and the camera with every default written out. A question proves the files before it
//! comes here, so what is kept can save work and never change an answer. A process that
//! answers one question keeps the same things and has no second use for them.
use crate::{
	camera::Camera,
	evaluate::{Part, Revision},
	failure::Result,
	studio::{self, Frame, Pass, Silhouette, Stand, Studio},
};
use leptoskit_3d::Asset;
use serde_json::{Value, json};
use std::{path::PathBuf, rc::Rc};

/// Bytes of pixels and PNG files that are kept.
pub const PICTURE_BYTES: usize = 64 << 20;
/// Bytes of published files whose models stay loaded.
pub const MODEL_BYTES: usize = 128 << 20;
/// Outlines that are kept, a hundred bytes or so each.
const OUTLINES: usize = 1024;

/// Things by name, up to a total weight. The one used longest ago goes first, and the
/// newest stays whatever it weighs.
struct Kept<T> {
	most: usize,
	held: Vec<(String, usize, T)>,
}

impl<T> Kept<T> {
	const fn new(most: usize) -> Self {
		Self {
			most,
			held: Vec::new(),
		}
	}

	fn get(&mut self, name: &str) -> Option<&T> {
		let at = self.held.iter().position(|(held, ..)| held == name)?;
		let found = self.held.remove(at);
		self.held.push(found);
		self.held.last().map(|(.., thing)| thing)
	}

	/// Returns what had to go.
	fn put(&mut self, name: String, weight: usize, thing: T) -> Vec<T> {
		self.held.push((name, weight, thing));
		let mut total: usize = self.held.iter().map(|(_, weight, _)| weight).sum();
		let mut going = 0;

		while total > self.most && going + 1 < self.held.len() {
			total -= self.held[going].1;
			going += 1;
		}

		self.held.drain(..going).map(|(.., thing)| thing).collect()
	}
}

/// One part of a revision with the surface that it is asked about in.
pub struct Scene<'a> {
	/// Where the revision is.
	pub folder: PathBuf,
	pub record: &'a Revision,
	pub part: &'a Part,
	/// Plain clay, without the material and its textures.
	pub clay: bool,
}

impl Scene<'_> {
	pub fn load(&self) -> Result<Asset> {
		studio::model(&self.folder, &self.part.file, self.clay)
	}

	// The files that the scene is made of besides the model, each with its digest.
	fn textures(&self) -> impl Iterator<Item = (&str, &str, usize)> {
		let textures = self.record.textures.iter().filter(|_| !self.clay);
		textures.map(|t| (t.file.as_str(), t.sha256.as_str(), t.bytes))
	}

	// Everything that decides what stands in the studio. The floor goes by the bounds.
	fn name(&self) -> String {
		let textures: Vec<_> = self.textures().collect();
		let bounds = self.part.measured.bounds_m;
		json!([self.part.sha256, bounds, self.clay, textures]).to_string()
	}

	fn weight(&self) -> usize {
		self.part.bytes + self.textures().map(|(.., bytes)| bytes).sum::<usize>()
	}

	// No material or texture of a published model has a say in which pixels it covers, so
	// its outline is drawn without them, for a small part of the work.
	fn plain(&self) -> Self {
		Self {
			folder: self.folder.clone(),
			clay: true,
			..*self
		}
	}
}

/// A frame as it goes to disk: the file's bytes, and what names the pixels in it.
pub struct Drawn {
	pub frame: Frame,
	pub png: Vec<u8>,
	pub rgba_sha256: String,
}

impl Drawn {
	pub fn of(frame: Frame) -> Result<Self> {
		let (png, rgba_sha256) = rayon::join(|| frame.png(), || frame.sha256());
		Ok(Self {
			png: png?,
			rgba_sha256,
			frame,
		})
	}
}

struct Warm {
	studio: Studio,
	stands: Kept<Stand>,
	outlines: Kept<Silhouette>,
	pictures: Kept<Rc<Drawn>>,
}

impl Warm {
	fn open() -> Result<Self> {
		Ok(Self {
			studio: Studio::open()?,
			stands: Kept::new(MODEL_BYTES),
			outlines: Kept::new(OUTLINES),
			pictures: Kept::new(PICTURE_BYTES),
		})
	}

	fn draw(&mut self, scene: &Scene, camera: &Camera, pass: Pass) -> Result<Frame> {
		let name = scene.name();
		let stand = if let Some(stand) = self.stands.get(&name) {
			*stand
		} else {
			let bounds = scene.part.measured.bounds_m;
			let stand = self.studio.stage(scene.load()?, bounds)?;

			for gone in self.stands.put(name, scene.weight(), stand) {
				self.studio.strike(gone);
			}

			stand
		};
		self.studio.draw(stand, camera, pass)
	}

	fn silhouette(&mut self, scene: &Scene, camera: &Camera) -> Result<Silhouette> {
		let plain = scene.plain();
		let name = format!("{} {}", plain.name(), camera.to_value());

		if let Some(known) = self.outlines.get(&name) {
			return Ok(known.clone());
		}

		let silhouette = self.draw(&plain, camera, Pass::Mask)?.silhouette();
		self.outlines.put(name, 1, silhouette.clone());
		Ok(silhouette)
	}

	fn picture(&mut self, scene: &Scene, camera: &Camera) -> Result<Rc<Drawn>> {
		let name = format!("{} {}", scene.name(), camera.to_value());

		if let Some(known) = self.pictures.get(&name) {
			return Ok(known.clone());
		}

		let drawn = Rc::new(Drawn::of(self.draw(scene, camera, Pass::Picture)?)?);
		let weight = drawn.frame.rgba.len() + drawn.png.len();
		self.pictures.put(name, weight, drawn.clone());
		Ok(drawn)
	}
}

/// Opens the GPU when the first picture is asked for, and keeps it.
#[derive(Default)]
pub struct Session {
	warm: Option<Warm>,
}

impl Session {
	// A GPU can go away, or run out of memory. What is kept then goes too, so that the
	// next question starts with nothing, as it would in a process of its own.
	fn with<T>(&mut self, ask: impl FnOnce(&mut Warm) -> Result<T>) -> Result<T> {
		let mut warm = match self.warm.take() {
			Some(warm) => warm,
			None => Warm::open()?,
		};
		let answer = ask(&mut warm)?;
		self.warm = Some(warm);
		Ok(answer)
	}

	/// What draws the pictures.
	pub fn renderer(&mut self) -> Result<Value> {
		self.with(|warm| Ok(warm.studio.adapter()))
	}

	/// Which pixels a part covers.
	pub fn silhouette(&mut self, scene: &Scene, camera: &Camera) -> Result<Silhouette> {
		self.with(|warm| warm.silhouette(scene, camera))
	}

	pub fn picture(&mut self, scene: &Scene, camera: &Camera) -> Result<Rc<Drawn>> {
		self.with(|warm| warm.picture(scene, camera))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn what_was_used_longest_ago_goes_first() {
		let mut kept = Kept::new(10);
		assert!(kept.put("a".into(), 4, 'a').is_empty());
		assert!(kept.put("b".into(), 4, 'b').is_empty());
		assert_eq!(kept.get("a"), Some(&'a'));
		assert_eq!(kept.put("c".into(), 4, 'c'), ['b']);
		assert_eq!(kept.get("b"), None);

		// More than all of it may weigh, and still there for the next to ask for.
		assert_eq!(kept.put("d".into(), 40, 'd'), ['a', 'c']);
		assert_eq!(kept.get("d"), Some(&'d'));
		assert_eq!(kept.put("e".into(), 1, 'e'), ['d']);
	}
}
