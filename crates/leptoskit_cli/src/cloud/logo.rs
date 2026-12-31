//! A project's first logo. When `lk cloud deploy` or `lk cloud launch`
//! ships a project that has none, the app's own icon is drawn as a small
//! PNG and offered with `suggest_project_picture`, which keeps it only
//! while the project still has no logo and nobody took one away. Nothing
//! here fails or holds up a deploy: whatever goes wrong only means no logo.
//!
//! A repository isn't always trusted (CI deploys pull requests), so the
//! icon must be a file inside the project, symlinks resolved, of at most
//! [`MAX_SOURCE_BYTES`]; a PNG decodes to at most [`MAX_DECODED_SIDE`]
//! pixels a side; and an SVG is drawn without reading any other file.

use std::io::Read as _;
use std::path::Path;
use std::path::PathBuf;
use std::time::Duration;

use anyhow::Context as _;
use anyhow::Result;
use anyhow::ensure;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD as BASE64;
use image::RgbaImage;
use leptoskit_cloud::pictures;
use leptoskit_cloud::projects;
use leptoskit_config::IconPlatform;
use leptoskit_config::LeptoskitConfig;

use super::client::Client;
use crate::deploy::path_to_slashes;

/// The files an app's icon is looked for in when its configuration names
/// none that can be used, by preference: each in the app's directory, then
/// its assets directory, then its public one. The project scaffold ships
/// none of them.
pub const CONVENTIONAL: [&str; 7] = [
	"icon.svg",
	"logo.svg",
	"favicon.svg",
	"apple-touch-icon.png",
	"icon.png",
	"logo.png",
	"favicon.png",
];

/// The largest icon file read, in bytes.
pub const MAX_SOURCE_BYTES: u64 = 10 * 1024 * 1024;

/// The largest side a PNG icon may have, in pixels.
pub const MAX_DECODED_SIDE: u32 = 4096;

/// The sides tried, largest first, until the PNG fits
/// [`pictures::MAX_BYTES`], as the console tries them.
const SIDES: [u32; 2] = [256, 128];

/// How long each request about the logo may take.
const TIMEOUT: Duration = Duration::from_secs(5);

/// A logo drawn from one of the app's files.
#[derive(Debug)]
pub struct Logo {
	/// The file, relative to the app's directory, with `/` separators as in
	/// `leptoskit.toml`.
	pub source: PathBuf,
	/// The picture, as the cloud keeps it.
	pub png: Vec<u8>,
}

/// What looking for a logo found.
#[derive(Debug, Default)]
pub struct Found {
	/// The first file that could be drawn.
	pub logo: Option<Logo>,
	/// Why each icon the app's configuration names, and has, couldn't be
	/// used: one sentence each.
	pub refused: Vec<String>,
}

/// Looks for the app's icon: `app.icon` / `[app.icons]` for the web, then
/// `[app.icons.web].favicon`, then the [`CONVENTIONAL`] files. The first
/// one inside `project` (the directory shipped to the cloud) that can be
/// drawn is the logo. `app` is the directory holding `leptoskit.toml`.
#[must_use]
pub fn find(app: &Path, project: &Path, config: &LeptoskitConfig) -> Found {
	let mut found = Found::default();
	let Ok(project) = project.canonicalize() else {
		return found;
	};

	for (source, configured) in candidates(config) {
		let path = app.join(&source);

		// Only what's there is tried.
		if path.symlink_metadata().is_err() {
			continue;
		}

		let source = PathBuf::from(path_to_slashes(&source));

		match draw(&path, &project) {
			Ok(png) => {
				found.logo = Some(Logo { source, png });
				return found;
			}
			Err(error) if configured => found.refused.push(format!(
				"The app's icon {} can't be the project's logo: {error:#}.",
				source.display()
			)),
			Err(_) => {}
		}
	}

	found
}

/// Every file [`find`] tries, in order, and whether the app's
/// configuration names it.
fn candidates(config: &LeptoskitConfig) -> Vec<(PathBuf, bool)> {
	let favicon = config
		.app
		.icons
		.as_ref()
		.and_then(|icons| icons.web.as_ref())
		.and_then(|web| web.favicon.clone());
	let mut candidates: Vec<(PathBuf, bool)> = config
		.app
		.icon_image(IconPlatform::Web)
		.into_iter()
		.chain(favicon)
		.map(|path| (path, true))
		.collect();
	let inputs = config.resolve_target(None).map_or_else(
		|_| config.build.inputs.clone(),
		|target| target.build.inputs,
	);
	let directories = [PathBuf::new(), inputs.assets, inputs.public];

	for name in CONVENTIONAL {
		for directory in &directories {
			let path = directory.join(name);

			if !candidates.iter().any(|(seen, _)| *seen == path) {
				candidates.push((path, false));
			}
		}
	}

	candidates
}

/// `path` as a logo, if it is a file inside `project` that draws as one.
fn draw(path: &Path, project: &Path) -> Result<Vec<u8>> {
	let real = path.canonicalize().context("it can't be read")?;
	ensure!(real.starts_with(project), "it is outside the project");
	let file = std::fs::File::open(&real).context("it can't be read")?;
	ensure!(file.metadata()?.is_file(), "it isn't a file");
	let mut bytes = Vec::new();
	file.take(MAX_SOURCE_BYTES + 1)
		.read_to_end(&mut bytes)
		.context("it can't be read")?;
	ensure!(
		u64::try_from(bytes.len()).unwrap_or(u64::MAX) <= MAX_SOURCE_BYTES,
		"it is larger than {} MB",
		MAX_SOURCE_BYTES / 1024 / 1024
	);
	let svg = real
		.extension()
		.is_some_and(|extension| extension.eq_ignore_ascii_case("svg"));

	if svg {
		logo(|side| {
			crate::icons::draw_svg_with(&bytes, side, &sealed())
				.map_err(|_| anyhow::anyhow!("it isn't an SVG that can be drawn"))
		})
	} else {
		let image = decoded(&bytes)?;
		let (width, height) = image.dimensions();
		ensure!(
			width.min(height) >= pictures::MIN_SIDE,
			"it is {width}×{height} pixels, and a logo needs at least {} a side",
			pictures::MIN_SIDE
		);
		logo(|side| Ok(fitted(&image, side)))
	}
}

/// What an SVG is read with here: like the default, except that an
/// `<image>` naming a file draws nothing, since the default reads whatever
/// path it names and would copy that file into the logo. Images inside the
/// SVG itself, as `data:` addresses, are still drawn.
fn sealed() -> resvg::usvg::Options<'static> {
	let mut options = resvg::usvg::Options::default();
	options.image_href_resolver.resolve_string = Box::new(|_, _| None);
	options
}

/// A PNG of at most [`MAX_DECODED_SIDE`] pixels a side.
fn decoded(bytes: &[u8]) -> Result<RgbaImage> {
	let mut reader =
		image::ImageReader::with_format(std::io::Cursor::new(bytes), image::ImageFormat::Png);
	let mut limits = image::Limits::default();
	limits.max_image_width = Some(MAX_DECODED_SIDE);
	limits.max_image_height = Some(MAX_DECODED_SIDE);
	reader.limits(limits);
	let image = reader.decode().map_err(|error| match error {
		image::ImageError::Limits(_) => {
			anyhow::anyhow!("it is larger than {MAX_DECODED_SIDE}×{MAX_DECODED_SIDE} pixels")
		}
		_ => anyhow::anyhow!("it isn't a PNG or an SVG"),
	})?;
	Ok(image.to_rgba8())
}

/// `image` whole, centered on a transparent square `side` pixels across.
fn fitted(image: &RgbaImage, side: u32) -> RgbaImage {
	let (width, height) = image.dimensions();
	let longest = u64::from(width.max(height));
	let scaled = |length: u32| {
		u32::try_from(u64::from(length) * u64::from(side) / longest)
			.unwrap_or(side)
			.clamp(1, side)
	};
	let (drawn_width, drawn_height) = (scaled(width), scaled(height));
	let resized = image::imageops::resize(
		image,
		drawn_width,
		drawn_height,
		image::imageops::FilterType::Lanczos3,
	);
	let mut canvas = RgbaImage::new(side, side);
	image::imageops::overlay(
		&mut canvas,
		&resized,
		i64::from((side - drawn_width) / 2),
		i64::from((side - drawn_height) / 2),
	);
	canvas
}

/// The PNG `draw` makes at the largest of [`SIDES`] that fits the cloud's
/// limit, refusing one that shows nothing.
fn logo(draw: impl Fn(u32) -> Result<RgbaImage>) -> Result<Vec<u8>> {
	for side in SIDES {
		let image = draw(side)?;
		ensure!(image.pixels().any(|pixel| pixel[3] > 0), "it draws nothing");
		let png = crate::icons::encode(&image)?;

		if pictures::check(&png).is_ok() {
			return Ok(png);
		}
	}

	anyhow::bail!(
		"even at {} pixels it is over {} KiB",
		SIDES[SIDES.len() - 1],
		pictures::MAX_BYTES / 1024
	)
}

/// Offers `png` as `project`'s logo, and answers whether the cloud kept it.
///
/// # Errors
///
/// When the cloud can't be reached, refuses it, or doesn't know the
/// operation.
pub fn suggest(client: &Client, organization: &str, project: &str, png: &[u8]) -> Result<bool> {
	Ok(client
		.suggest_project_picture(projects::SuggestProjectPicture {
			organization: organization.to_owned(),
			project: project.to_owned(),
			png: BASE64.encode(png),
		})?
		.used)
}

/// After a deployment is accepted: gives a project without a logo the
/// app's icon. Answers what to tell the person: that the icon was used, and
/// why an icon the app's configuration names couldn't be. Never fails.
pub fn offer(
	client: &Client,
	app: &Path,
	project_root: &Path,
	config: &LeptoskitConfig,
	organization: &str,
	project: &str,
) -> Vec<String> {
	let client = client.waiting_at_most(TIMEOUT);
	let has_one = client
		.project(projects::Project {
			organization: organization.to_owned(),
			slug: project.to_owned(),
		})
		.map(|detail| detail.project.picture.is_some());

	// One that has a logo, or a cloud that can't say, is left alone.
	if has_one.unwrap_or(true) {
		return Vec::new();
	}

	let Found { logo, mut refused } = find(app, project_root, config);

	if let Some(logo) = logo
		&& suggest(&client, organization, project, &logo.png).unwrap_or(false)
	{
		refused.push(format!(
			"Used {} as the project's logo. Change it in the project's settings.",
			logo.source.display()
		));
	}

	refused
}

#[cfg(test)]
mod tests;
