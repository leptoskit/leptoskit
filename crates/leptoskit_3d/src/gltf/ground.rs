//! Ground, in the `extras` of the materials that are part of it:
//!
//! ```json
//! { "name": "path", "extras": { "ground": {
//!   "mask": "landing_mask.ktx2", "origin_xz": [-18, 5], "size_m": 40,
//!   "layers": ["dry_clay", "damp_clay", "wet_silt"], "normal_scale": 0.39,
//!   "specular": { "dry": 0.034, "wet": 0.65 },
//!   "wet_roughness": 0.258, "wet_colour": [0.77, 0.72, 0.65]
//! } } }
//! ```
//!
//! A layer has three textures: `dry_clay_colour`, `dry_clay_normal` and
//! `dry_clay_surface`. They and the mask are images of the file, or files
//! beside it.

use serde::Deserialize;
use serde_json::Value;

use super::Document;
use super::LoadError;
use super::json;
use super::load_image;
use super::malformed;
use crate::asset::Ground;
use crate::asset::Image;
use crate::asset::NamedImage;

/// The most layers that the shader blends.
const MAX_LAYERS: usize = 3;
/// What a texture's file can end with, in the order they are looked for.
const ENDINGS: [&str; 4] = [".ktx2", ".png", ".jpg", ".jpeg"];

#[derive(Deserialize)]
struct Extras {
	mask: String,
	origin_xz: [f32; 2],
	size_m: f32,
	layers: Vec<String>,
	#[serde(default = "normal_scale")]
	normal_scale: f32,
	#[serde(default)]
	specular: Specular,
	#[serde(default = "wet_roughness")]
	wet_roughness: f32,
	#[serde(default = "wet_colour")]
	wet_colour: [f32; 3],
}

#[derive(Deserialize)]
#[serde(default)]
struct Specular {
	dry: f32,
	wet: f32,
}

impl Default for Specular {
	fn default() -> Self {
		Self { dry: 1.0, wet: 1.0 }
	}
}

fn normal_scale() -> f32 {
	1.0
}

// What water does to an ordinary material: `WET` in `surface.wgsl`.
fn wet_roughness() -> f32 {
	0.25
}

fn wet_colour() -> [f32; 3] {
	[0.7; 3]
}

/// The grounds of one file. Its materials repeat the one they are part of,
/// which loads once.
#[derive(Default)]
pub(super) struct Grounds {
	pub loaded: Vec<Ground>,
	/// What the file said of each.
	said: Vec<Value>,
}

impl Grounds {
	/// Which ground `material` is part of, if any.
	pub fn read(
		&mut self,
		material: &json::Material,
		document: &Document<'_>,
		resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
	) -> Result<Option<usize>, LoadError> {
		let Some(said) = material
			.extras
			.as_ref()
			.and_then(|extras| extras.get("ground"))
		else {
			return Ok(None);
		};

		if let Some(index) = self.said.iter().position(|earlier| earlier == said) {
			return Ok(Some(index));
		}

		let extras = Extras::deserialize(said)
			.map_err(|error| malformed(format!("a material's ground does not parse: {error}")))?;
		self.loaded.push(extras.load(document, resolve)?);
		self.said.push(said.clone());
		Ok(Some(self.loaded.len() - 1))
	}
}

impl Extras {
	fn load(
		&self,
		document: &Document<'_>,
		resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
	) -> Result<Ground, LoadError> {
		if self.layers.is_empty() || self.layers.len() > MAX_LAYERS {
			return Err(malformed(format!(
				"a ground has {} layers, and can have 1 to {MAX_LAYERS}",
				self.layers.len()
			)));
		}

		let placed = self.origin_xz.iter().all(|at| at.is_finite());

		if !placed || !self.size_m.is_finite() || self.size_m <= 0.0 {
			return Err(malformed("a ground's mask covers no part of the world"));
		}

		let mut kind = |suffix: &str| {
			let layers: Vec<NamedImage> = self
				.layers
				.iter()
				.map(|layer| find(&format!("{layer}_{suffix}"), document, resolve))
				.collect::<Result<_, _>>()?;
			alike(&layers)?;
			Ok::<_, LoadError>(layers)
		};
		let (colors, normals, surfaces) = (kind("colour")?, kind("normal")?, kind("surface")?);
		let unit = |value: f32| value.clamp(0.0, 1.0);

		Ok(Ground {
			mask: find(&self.mask, document, resolve)?,
			colors,
			normals,
			surfaces,
			corner: self.origin_xz,
			side: self.size_m,
			normal_scale: self.normal_scale.clamp(0.0, 8.0),
			strength: [self.specular.dry, self.specular.wet].map(unit),
			wet_roughness: unit(self.wet_roughness),
			wet_color: self.wet_colour.map(unit),
		})
	}
}

/// The texture called `name`, with or without its ending: one of the file's
/// images, or else a file beside it.
fn find(
	name: &str,
	document: &Document<'_>,
	resolve: &mut dyn FnMut(&str) -> Result<Vec<u8>, String>,
) -> Result<NamedImage, LoadError> {
	let is_named = |given: &Option<String>| {
		given
			.as_deref()
			.is_some_and(|given| without_ending(given) == without_ending(name))
	};

	if let Some(image) = document
		.root
		.images
		.iter()
		.find(|image| is_named(&image.name) || is_named(&image.uri))
	{
		return load_image(document, image, resolve);
	}

	let files: Vec<String> = if without_ending(name) == name {
		ENDINGS.map(|ending| format!("{name}{ending}")).into()
	} else {
		vec![name.to_owned()]
	};
	let mut missing = None;

	for uri in files {
		let image = json::Image {
			uri: Some(uri),
			..json::Image::default()
		};

		match load_image(document, &image, resolve) {
			Err(LoadError::Resource(error)) => missing = missing.or(Some(error)),
			loaded => return loaded,
		}
	}

	Err(LoadError::Resource(format!(
		"the ground needs a texture named {name:?}: {}",
		missing.unwrap_or_default()
	)))
}

fn without_ending(name: &str) -> &str {
	ENDINGS
		.iter()
		.find_map(|ending| name.strip_suffix(ending))
		.unwrap_or(name)
}

/// Checks that textures can be the layers of one.
fn alike(images: &[NamedImage]) -> Result<(), LoadError> {
	let (first, others) = images.split_first().expect("a ground has a layer");
	let layout_of =
		|image: &NamedImage| layout(&image.resident().expect("still loading the ground"));

	match others
		.iter()
		.find(|other| layout_of(other) != layout_of(first))
	{
		None => Ok(()),
		Some(other) => Err(LoadError::Image(format!(
			"a ground's layers must be alike, but {} is {} and {} is {}",
			first.name,
			layout_of(first),
			other.name,
			layout_of(other),
		))),
	}
}

/// How a texture is stored. Its colour space does not matter, because the
/// engine reads each texture as what it is for.
fn layout(image: &Image) -> String {
	let Image { width, height, .. } = image;

	match &image.ktx2 {
		None => format!("{width}×{height} pixels"),
		Some(ktx2) => format!(
			"{width}×{height} {:?} with {} mips",
			ktx2.format.with_srgb(false),
			ktx2.levels.len()
		),
	}
}
