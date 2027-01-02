//! Draws a published model with the renderer the game draws with, and reads the
//! pixels back. Nothing here knows a store: it takes a model, a camera and a pass.
use crate::{
	camera::{Camera, Edges, single},
	digest,
	failure::{Code, Failure, Result},
	package,
};
use glam::Vec3;
use leptoskit_3d::{
	AntiAliasing, Asset, AssetId, Backdrop, Event, Gpu, Light, NodeId, Op, PostProcessConfig,
	ProceduralMaterial, Renderer, ShadowConfig, Transform,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc};

/// The floor is this many times as wide as the model's largest side.
pub const GROUND_SPAN: f32 = 20.;
/// Shadow maps reach this many times the eye's distance to the target.
pub const SHADOW_REACH: f32 = 4.;
/// Linear RGB of a model drawn as clay, with its roughness.
pub const CLAY: ([f32; 3], f32) = ([0.3, 0.27, 0.24], 0.9);
/// Linear RGB of the floor, with its roughness.
pub const FLOOR: ([f32; 3], f32) = ([0.2, 0.2, 0.2], 0.9);
/// A pixel belongs to the model when at least half of it is covered.
const COVERED: u8 = 128;
// The scene asks for an asset by a path before it takes one. Nothing is read from these.
const MODEL: (AssetId, NodeId, &str) = (AssetId(1), NodeId(1), "model.glb");
const GROUND: (AssetId, NodeId, &str) = (AssetId(2), NodeId(2), "floor.glb");
const CHANNELS: usize = 4;

/// What a draw is for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pass {
	/// The picture: backdrop, light, floor and the camera's edge smoothing.
	Picture,
	/// The model alone on nothing, so that alpha says which pixels it covers.
	Mask,
}

/// Rows of RGBA bytes from the top left, as the renderer read them back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
	pub width: u32,
	pub height: u32,
	pub rgba: Vec<u8>,
}

/// Which pixels a model covers, from a [`Pass::Mask`] frame.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Silhouette {
	pub covered_pixels: usize,
	/// The covered share of the picture, from 0 to 1.
	pub coverage: f64,
	/// Left, top, width and height of everything the model touches.
	pub box_px: Option<[u32; 4]>,
	/// The mean place of the covered pixels, from the top left.
	pub centre_px: Option<[f64; 2]>,
	/// The sides of the picture that cut the model off.
	pub cut_by: Vec<&'static str>,
}

/// How far two frames of one size are apart, in steps of 1/255.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Difference {
	/// Mean absolute difference over every channel of every pixel.
	pub mean: f64,
	/// The largest difference of any channel.
	pub max: u8,
	/// Pixels where any channel differs.
	pub different_pixels: usize,
	/// Pixels where a channel differs by more than `threshold`.
	pub over_threshold: usize,
	pub threshold: u8,
	/// Left, top, width and height of the pixels that differ.
	pub box_px: Option<[u32; 4]>,
}

/// Left, top, width and height around the pixels `inside` accepts.
fn bounds(width: u32, height: u32, inside: impl Fn(usize) -> bool) -> Option<[u32; 4]> {
	let mut found: Option<[u32; 4]> = None;

	for y in 0..height {
		for x in 0..width {
			if inside((y * width + x) as usize) {
				let [left, top, right, bottom] = found.unwrap_or([x, y, x, y]);
				found = Some([left.min(x), top.min(y), right.max(x), bottom.max(y)]);
			}
		}
	}

	found.map(|[left, top, right, bottom]| [left, top, right - left + 1, bottom - top + 1])
}

impl Frame {
	/// SHA-256 of the RGBA bytes alone, row after row, whatever file later holds them.
	/// Anything that decodes the PNG can check it.
	pub fn sha256(&self) -> String {
		digest::sha256(&self.rgba)
	}

	pub fn png(&self) -> Result<Vec<u8>> {
		let mut bytes = Vec::new();
		let mut encoder = png::Encoder::new(&mut bytes, self.width, self.height);
		encoder.set_color(png::ColorType::Rgba);
		encoder.set_depth(png::BitDepth::Eight);
		encoder.set_compression(png::Compression::Fast);
		let written = encoder
			.write_header()
			.and_then(|mut writer| writer.write_image_data(&self.rgba));
		written.map_err(|error| {
			Failure::new(
				Code::RenderFailed,
				format!("the picture could not be encoded as PNG: {error}"),
				"report this with the camera file",
			)
		})?;
		Ok(bytes)
	}

	fn alpha(&self, pixel: usize) -> u8 {
		self.rgba[pixel * CHANNELS + 3]
	}

	/// Reads a [`Pass::Mask`] frame.
	pub fn silhouette(&self) -> Silhouette {
		let pixels = (self.width * self.height) as usize;
		let (mut covered, mut sum) = (0_usize, [0_u64; 2]);

		for pixel in (0..pixels).filter(|&pixel| self.alpha(pixel) >= COVERED) {
			covered += 1;
			sum[0] += pixel as u64 % u64::from(self.width);
			sum[1] += pixel as u64 / u64::from(self.width);
		}

		let box_px = bounds(self.width, self.height, |pixel| self.alpha(pixel) > 0);
		let cut_by = box_px.map_or_else(Vec::new, |[left, top, width, height]| {
			[
				("left", left == 0),
				("top", top == 0),
				("right", left + width == self.width),
				("bottom", top + height == self.height),
			]
			.into_iter()
			.filter_map(|(side, cut)| cut.then_some(side))
			.collect()
		});
		Silhouette {
			covered_pixels: covered,
			coverage: covered as f64 / pixels as f64,
			box_px,
			// A hundredth of a pixel is as fine as half-covered edges can say.
			centre_px: (covered > 0).then(|| {
				sum.map(|total| ((total as f64 / covered as f64 + 0.5) * 100.).round() / 100.)
			}),
			cut_by,
		}
	}

	/// Measures how far `other` is from this frame, and draws where. The picture
	/// holds each channel's difference times the returned gain: the largest whole
	/// number that keeps every channel in range, so that a faint change shows.
	pub fn compare(&self, other: &Self, threshold: u8) -> (Difference, Self, u8) {
		assert_eq!(
			(self.width, self.height),
			(other.width, other.height),
			"two frames from one camera have one size"
		);
		let apart: Vec<u8> = self
			.rgba
			.iter()
			.zip(&other.rgba)
			.map(|(a, b)| a.abs_diff(*b))
			.collect();
		let max = apart.iter().copied().max().unwrap_or(0);
		let worst = |pixel: usize| {
			apart[pixel * CHANNELS..(pixel + 1) * CHANNELS]
				.iter()
				.copied()
				.max()
				.unwrap_or(0)
		};
		let pixels = (self.width * self.height) as usize;
		let gain = u8::MAX / max.max(1);
		let mut rgba = Vec::with_capacity(apart.len());

		for pixel in apart.as_chunks::<CHANNELS>().0 {
			// Alpha's difference shows as grey, so a changed outline is never hidden.
			rgba.extend(pixel[..3].iter().map(|c| c.max(&pixel[3]) * gain));
			rgba.push(u8::MAX);
		}

		let difference = Difference {
			mean: apart.iter().map(|&d| u64::from(d)).sum::<u64>() as f64 / apart.len() as f64,
			max,
			different_pixels: (0..pixels).filter(|&pixel| worst(pixel) > 0).count(),
			over_threshold: (0..pixels)
				.filter(|&pixel| worst(pixel) > threshold)
				.count(),
			threshold,
			box_px: bounds(self.width, self.height, |pixel| worst(pixel) > 0),
		};
		let picture = Self {
			width: self.width,
			height: self.height,
			rgba,
		};
		(difference, picture, gain)
	}

	/// Frames of one size side by side, row after row, on black.
	pub fn sheet(frames: &[Self], columns: u32) -> Self {
		let (width, height) = frames.first().map_or((0, 0), |f| (f.width, f.height));
		let rows = (frames.len() as u32).div_ceil(columns.max(1));
		let row_bytes = (width * columns) as usize * CHANNELS;
		let mut rgba = vec![0; row_bytes * (height * rows) as usize];

		for (index, frame) in frames.iter().enumerate() {
			let (column, row) = (index as u32 % columns, index as u32 / columns);

			for (y, line) in frame
				.rgba
				.chunks_exact(width as usize * CHANNELS)
				.enumerate()
			{
				let start = (row * height) as usize * row_bytes
					+ y * row_bytes + (column * width) as usize * CHANNELS;
				rgba[start..start + line.len()].copy_from_slice(line);
			}
		}

		Self {
			width: width * columns,
			height: height * rows,
			rgba,
		}
	}
}

fn failed(error: impl std::fmt::Display) -> Failure {
	Failure::new(
		Code::RenderFailed,
		format!("the renderer could not draw the picture: {error}"),
		"lower `size` in the camera file; if it still fails, report it with the camera file",
	)
}

/// The floor for a model with `bounds`, and where its middle goes: under the model's
/// middle, at its lowest point.
pub fn floor(bounds: [[f32; 3]; 2]) -> (Asset, [f32; 3]) {
	let [lower, upper] = bounds.map(Vec3::from);
	let span = (upper - lower).max_element().max(1e-3) * GROUND_SPAN;
	let centre = (lower + upper) / 2.;
	let ([red, green, blue], roughness) = FLOOR;
	let material = ProceduralMaterial::new()
		.base_color([red, green, blue, 1.])
		.roughness(roughness);
	(
		Asset::plane(span, span, 1, material),
		[centre.x, lower.y, centre.z],
	)
}

/// One GPU device for the process. Shaders and pipelines are compiled once in it.
pub struct Studio {
	gpu: Gpu,
}

impl Studio {
	/// Finds a GPU, or a software adapter that stands in for one.
	pub fn open() -> Result<Self> {
		let gpu = Gpu::headless().map_err(|error| {
			if !error.is_unavailable() {
				return failed(error);
			}

			Failure::new(
				Code::NoAdapter,
				format!("this machine has nothing to draw with: {error}"),
				"install a GPU driver, or a software one: put the Vulkan loader on the \
				 library path and point VK_DRIVER_FILES at Mesa's lavapipe `lvp_icd` file",
			)
		})?;
		Ok(Self { gpu })
	}

	/// What drew the pictures. Pixels are only comparable on one of these.
	pub fn adapter(&self) -> Value {
		let info = self.gpu.adapter().get_info();
		json!({
			"adapter": info.name,
			"backend": format!("{:?}", info.backend),
			"kind": format!("{:?}", info.device_type),
			"driver": format!("{} {}", info.driver, info.driver_info).trim(),
			"tier": format!("{:?}", self.gpu.tier()),
		})
	}

	/// Puts `model` in an empty scene, over a floor at the lowest point of `bounds`.
	pub fn stage(&self, model: Model, bounds: [[f32; 3]; 2]) -> Result<Stage> {
		let outline = model.outline.map(|outline| self.scene(outline, bounds));
		Ok(Stage {
			renderer: self.scene(model.shown, bounds)?,
			outline: outline.transpose()?,
		})
	}

	fn scene(&self, model: Asset, bounds: [[f32; 3]; 2]) -> Result<Renderer> {
		let (floor, under) = floor(bounds);
		let mut renderer = Renderer::new(&self.gpu);
		let world = renderer.world_mut();
		let spawn = |(asset, node, path): (AssetId, NodeId, &str)| {
			[
				Op::LoadAsset {
					asset,
					path: path.to_owned(),
				},
				Op::Spawn {
					node,
					asset: Some(asset),
					parent: None,
				},
			]
		};
		world.apply(spawn(MODEL).into_iter().chain(spawn(GROUND)));
		world.apply([Op::SetTransform {
			node: GROUND.1,
			transform: Transform {
				translation: under,
				..Transform::IDENTITY
			},
		}]);
		// The assets are in memory already, so nothing is left to fetch by path.
		world.take_loads();
		world.asset_loaded(MODEL.0, Ok(Arc::new(model)));
		world.asset_loaded(GROUND.0, Ok(Arc::new(floor)));

		for event in world.take_events() {
			if let Event::AssetFailed { message, .. } = event {
				return Err(failed(message));
			}
		}

		Ok(renderer)
	}
}

/// One model in the studio, ready to be drawn from any camera.
pub struct Stage {
	renderer: Renderer,
	/// Draws the masks. None when `renderer` has nothing to spare for them.
	outline: Option<Renderer>,
}

impl Stage {
	pub fn draw(&mut self, camera: &Camera, pass: Pass) -> Result<Frame> {
		let view = camera.view();
		let picture = pass == Pass::Picture;
		let over_time = picture && camera.edges == Edges::OverTime;
		let [red, green, blue] = single(camera.backdrop);
		let distance = (Vec3::from(single(camera.target_m)) - view.eye).length();
		let renderer = match &mut self.outline {
			Some(outline) if pass == Pass::Mask => outline,
			_ => &mut self.renderer,
		};
		renderer.world_mut().apply([
			Op::SetCamera {
				transform: Transform {
					translation: view.eye.to_array(),
					rotation: view.rotation.to_array(),
					..Transform::IDENTITY
				},
				fov_y: view.fov_y,
				near: view.near,
				far: view.far,
			},
			// The game lights its models with shadow maps, never with the soft
			// shadow under a model, so that one stays off here too.
			Op::SetLight(Light {
				direction: single(camera.light.travel()),
				color: single(camera.light.colour),
				intensity: camera.light.intensity as f32,
				ambient: camera.light.ambient as f32,
				shadow: 0.,
				camera_space: false,
			}),
			Op::SetBackdrop(if picture {
				Backdrop::Color([red, green, blue, 1.])
			} else {
				Backdrop::Transparent
			}),
			Op::SetExposure(camera.exposure as f32),
			Op::SetShadows(ShadowConfig {
				enabled: picture && camera.ground,
				max_distance: distance * SHADOW_REACH,
				..ShadowConfig::default()
			}),
			Op::SetPostProcess(PostProcessConfig {
				hdr: over_time,
				anti_aliasing: if over_time {
					AntiAliasing::OverTime
				} else {
					AntiAliasing::Samples
				},
				..PostProcessConfig::default()
			}),
			Op::SetVisible {
				node: GROUND.1,
				visible: picture && camera.ground,
			},
		]);
		renderer.advance(0.);
		let [width, height] = camera.size;
		let rgba = renderer.render_to_rgba(width, height).map_err(failed)?;
		let waiting = renderer.stats().waiting;

		if waiting > 0 {
			return Err(failed(format!("{waiting} parts were still being prepared")));
		}

		Ok(Frame {
			width,
			height,
			rgba,
		})
	}
}

fn unreadable(file: &str, why: impl std::fmt::Display) -> Failure {
	Failure::new(
		Code::InvalidStore,
		format!("the published `{file}` no longer loads: {why}"),
		"evaluate the recipe again; a published file was changed or removed",
	)
}

// A glTF binary is a 12-byte header and two chunks, each behind its length and tag.
fn chunks(glb: &[u8]) -> Option<(Value, &[u8])> {
	let length =
		|at: usize| Some(u32::from_le_bytes(glb.get(at..at + 4)?.try_into().ok()?) as usize);
	let text = length(12)?;
	let document = serde_json::from_slice(glb.get(20..20 + text)?).ok()?;
	let data = 20 + text;
	Some((document, glb.get(data + 8..data + 8 + length(data)?)?))
}

/// The same geometry with one plain material and no texture, to judge form alone.
fn clay(glb: &[u8]) -> Option<Vec<u8>> {
	let (mut document, data) = chunks(glb)?;
	let ([red, green, blue], roughness) = CLAY;

	for material in document["materials"].as_array_mut()? {
		*material = json!({
			"name": material["name"],
			"pbrMetallicRoughness": {
				"baseColorFactor": [red, green, blue, 1],
				"metallicFactor": 0,
				"roughnessFactor": roughness,
			},
		});
	}

	let fields = document.as_object_mut()?;

	for textured in [
		"textures",
		"images",
		"samplers",
		"extensionsUsed",
		"extensionsRequired",
	] {
		fields.remove(textured);
	}

	Some(package::frame(
		document.to_string().into_bytes(),
		data.to_vec(),
	))
}

/// A published model, ready for a stage.
#[derive(Debug)]
pub struct Model {
	/// What a picture shows.
	pub shown: Asset,
	/// The same geometry as clay, when that is not what `shown` is. A mask says which
	/// pixels the model covers, and no material or texture of a published model has a say
	/// in that, so it is drawn without them for a small part of the work.
	pub outline: Option<Asset>,
}

/// Loads a published model as the game does, with the textures beside it.
pub fn model(folder: &Path, file: &str, as_clay: bool) -> Result<Model> {
	let path = folder.join(file);
	let bytes = fs::read(&path).map_err(|error| Failure::io("read", &path, &error))?;
	let load = |bytes: &[u8]| {
		Asset::from_slice_with(bytes, |name| package::beside(folder, name))
			.map_err(|error| unreadable(file, error))
	};
	let plain = clay(&bytes).ok_or_else(|| unreadable(file, "it is not a glTF binary"))?;
	let plain = load(&plain)?;
	Ok(if as_clay {
		Model {
			shown: plain,
			outline: None,
		}
	} else {
		Model {
			shown: load(&bytes)?,
			outline: Some(plain),
		}
	})
}
