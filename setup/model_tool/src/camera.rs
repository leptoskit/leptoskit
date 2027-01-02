//! A locked camera: a file that holds everything but the revision that decides a
//! picture. The same file and the same revision give the same picture on one GPU.
//!
//! The file keeps its numbers as they were written. The renderer draws in single
//! precision, and [`Camera::view`] and [`single`] are where they are narrowed.
use crate::{
	evaluate,
	failure::{Code, Failure, Result},
	strict::{self, Fault},
};
use glam::{DQuat, DVec3, Mat3, Quat, Vec3};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::path::Path;

pub const VERSION: u64 = 1;
/// Pixels along either side of a picture.
pub const SIDE: [u32; 2] = [16, 4096];
/// Degrees of vertical field of view.
pub const FOV_DEG: [f64; 2] = [1., 120.];
/// Metres between the eye and the target.
pub const DISTANCE_M: [f64; 2] = [1e-3, 10_000.];
pub const EXPOSURE: [f64; 2] = [0.01, 100.];
pub const INTENSITY: [f64; 2] = [0., 100.];
pub const AMBIENT: [f64; 2] = [0., 10.];
pub const MAX_NAME: usize = 32;
/// The nearest and farthest distances drawn, as factors of the distance to the target.
pub const CLIP: [f32; 2] = [0.01, 100.];
// Closer to straight up or down than this, +Y cannot say which way is up.
const VERTICAL: f32 = 0.999;
// An eye that the tool works out is kept to the micrometre, so that it is short to
// write down.
const PLACES: f64 = 1e6;

fn kept(vector: DVec3) -> [f64; 3] {
	// Adding zero turns a negative zero into a plain one.
	vector
		.to_array()
		.map(|value| (value * PLACES).round() / PLACES + 0.)
}

/// Three numbers of a camera as the renderer takes them.
pub fn single(values: [f64; 3]) -> [f32; 3] {
	values.map(|value| value as f32)
}

/// The directional light of the studio. The environment lights the rest.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Light {
	/// The way the light travels, in world space and of any length but zero. Kept as it was
	/// written; [`Light::travel`] is what is drawn.
	#[serde(default = "Light::direction")]
	pub direction: [f64; 3],
	/// Linear RGB.
	#[serde(default = "Light::colour")]
	pub colour: [f64; 3],
	#[serde(default = "Light::intensity")]
	pub intensity: f64,
	/// How strongly the studio's environment lights the model; 1 is as baked.
	#[serde(default = "Light::ambient")]
	pub ambient: f64,
}

// The renderer's own defaults, written out so that a camera file never depends on them.
impl Light {
	const fn direction() -> [f64; 3] {
		[-0.4, -1., -0.6]
	}

	const fn colour() -> [f64; 3] {
		[1., 0.97, 0.92]
	}

	const fn intensity() -> f64 {
		3.
	}

	const fn ambient() -> f64 {
		1.
	}
}

impl Light {
	/// The way the light travels, one long: what the renderer takes, and what a turntable
	/// turns. Only the proportions of `direction` count. Its largest part is made one first,
	/// because the square of a part may be more, or less, than any number holds.
	pub fn travel(&self) -> [f64; 3] {
		let way = DVec3::from(self.direction);
		(way / way.abs().max_element()).normalize().to_array()
	}
}

impl Default for Light {
	fn default() -> Self {
		Self {
			direction: Self::direction(),
			colour: Self::colour(),
			intensity: Self::intensity(),
			ambient: Self::ambient(),
		}
	}
}

/// How edges are smoothed, as the game's settings name it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Edges {
	/// Four samples in each pixel of one frame.
	#[default]
	Samples,
	/// One sample in each pixel, moved and mixed over many frames, in high dynamic range.
	OverTime,
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Camera {
	/// Names the pictures this camera takes.
	pub name: String,
	pub eye_m: [f64; 3],
	pub target_m: [f64; 3],
	pub fov_y_deg: f64,
	/// Width and height in pixels.
	pub size: [u32; 2],
	#[serde(default = "Camera::exposure")]
	pub exposure: f64,
	#[serde(default)]
	pub light: Light,
	/// Linear RGB behind the model.
	#[serde(default = "Camera::backdrop")]
	pub backdrop: [f64; 3],
	/// A flat floor under the model that takes its shadow.
	#[serde(default)]
	pub ground: bool,
	#[serde(default)]
	pub edges: Edges,
}

/// Where the renderer's camera sits: it looks along its own -Z with +Y up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
	pub eye: Vec3,
	pub rotation: Quat,
	/// The way that is up in the picture, in world space.
	pub up: Vec3,
	pub fov_y: f32,
	pub near: f32,
	pub far: f32,
}

fn invalid(field: &str, message: impl Into<String>, next: impl Into<String>) -> Failure {
	Failure::new(Code::InvalidCamera, message, next).field(field)
}

fn within(field: &str, value: f64, [low, high]: [f64; 2]) -> Result<()> {
	if value.is_finite() && (low..=high).contains(&value) {
		return Ok(());
	}

	Err(invalid(
		field,
		format!("`{field}` is {value}"),
		format!("set `{field}` between {low} and {high}"),
	)
	.measured(json!(value))
	.allowed(json!([low, high])))
}

fn finite(field: &str, values: [f64; 3]) -> Result<()> {
	if values.iter().all(|value| value.is_finite()) {
		return Ok(());
	}

	Err(invalid(
		field,
		format!("`{field}` holds a number that is not finite"),
		format!("give `{field}` three finite numbers"),
	))
}

impl Camera {
	const fn exposure() -> f64 {
		1.
	}

	const fn backdrop() -> [f64; 3] {
		[0.135, 0.125, 0.11]
	}

	/// Reads and validates a camera file.
	pub fn load(path: &Path) -> Result<Self> {
		let text = String::from_utf8(evaluate::written(path)?).map_err(|_| {
			Failure::new(
				Code::InvalidCamera,
				format!("{} is not UTF-8 text", path.display()),
				"write the camera as one JSON object; `describe camera` shows one",
			)
		})?;
		Self::parse(&text)
	}

	pub fn parse(text: &str) -> Result<Self> {
		let unreadable = |fault: Fault| {
			let failure = Failure::new(
				Code::InvalidCamera,
				format!("the camera file does not read: {}", fault.message),
				"fix the field that is named; `describe camera` lists every field",
			);

			if fault.path.is_empty() {
				failure
			} else {
				failure.field(fault.path)
			}
		};
		let mut document = strict::parse(text).map_err(unreadable)?;
		let version = document
			.as_object_mut()
			.and_then(|fields| fields.remove("version"));

		if version != Some(json!(VERSION)) {
			return Err(Failure::new(
				Code::UnsupportedVersion,
				"the camera file has no `version` this tool reads",
				format!("set `version` to {VERSION}"),
			)
			.field("version")
			.measured(version.unwrap_or(Value::Null))
			.allowed(json!([VERSION])));
		}

		let camera: Self = strict::read(document).map_err(unreadable)?;
		camera.validate()?;
		Ok(camera)
	}

	/// The file with every default written out, which is what names a picture.
	pub fn to_value(&self) -> Value {
		let mut document = json!(self);
		document["version"] = json!(VERSION);
		document
	}

	fn validate(&self) -> Result<()> {
		let plain = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_';

		if self.name.is_empty() || self.name.len() > MAX_NAME || !self.name.chars().all(plain) {
			return Err(invalid(
				"name",
				format!("the camera name `{}` cannot name a file", self.name),
				format!("use 1 to {MAX_NAME} of a-z, 0-9, `-` and `_`"),
			));
		}

		finite("eyeM", self.eye_m)?;
		finite("targetM", self.target_m)?;
		let distance = (DVec3::from(self.target_m) - DVec3::from(self.eye_m)).length();

		if !(DISTANCE_M[0]..=DISTANCE_M[1]).contains(&distance) {
			return Err(invalid(
				"eyeM",
				format!("the eye is {distance} m from the target"),
				format!(
					"move `eyeM` so that it is {} to {} m from `targetM`",
					DISTANCE_M[0], DISTANCE_M[1]
				),
			)
			.measured(json!(distance))
			.allowed(json!(DISTANCE_M)));
		}

		within("fovYDeg", self.fov_y_deg, FOV_DEG)?;

		for (axis, side) in ["size[0]", "size[1]"].into_iter().zip(self.size) {
			if !(SIDE[0]..=SIDE[1]).contains(&side) {
				return Err(invalid(
					axis,
					format!("`{axis}` is {side} pixels"),
					format!("set `{axis}` between {} and {}", SIDE[0], SIDE[1]),
				)
				.measured(json!(side))
				.allowed(json!(SIDE)));
			}
		}

		within("exposure", self.exposure, EXPOSURE)?;
		finite("light.direction", self.light.direction)?;

		if self.light.direction == [0.; 3] {
			return Err(invalid(
				"light.direction",
				"`light.direction` has no length",
				"give the way the light travels, such as [-0.4, -1, -0.6]",
			));
		}

		within("light.intensity", self.light.intensity, INTENSITY)?;
		within("light.ambient", self.light.ambient, AMBIENT)?;

		for (field, colour) in [
			("light.colour", self.light.colour),
			("backdrop", self.backdrop),
		] {
			for channel in colour {
				within(field, channel, [0., 1.])?;
			}
		}

		Ok(())
	}

	/// Where the renderer's camera sits. +Y is up in the picture, except for a view
	/// straight down, which has -Z up, and one straight up, which has +Z up.
	pub fn view(&self) -> View {
		let eye = Vec3::from(single(self.eye_m));
		let target = Vec3::from(single(self.target_m));
		let distance = (target - eye).length();
		// Each step rounds as the game's `Transform3d::looking_at` does, so that one
		// camera is one rotation in both, to the last bit.
		let forward = (target - eye).normalize();
		let towards_up = if forward.y.abs() > VERTICAL {
			Vec3::Z * forward.y.signum()
		} else {
			Vec3::Y
		};
		let right = forward.cross(towards_up).normalize();
		let up = right.cross(forward).normalize();
		View {
			eye,
			rotation: Quat::from_mat3(&Mat3::from_cols(right, up, -forward)).normalize(),
			up,
			fov_y: (self.fov_y_deg as f32).to_radians(),
			near: distance * CLIP[0],
			far: distance * CLIP[1],
		}
	}

	/// The camera after the eye and the light have turned about the vertical line
	/// through the target, which shows the model as a turntable would. No turn is
	/// the camera itself. Any other is kept to the micrometre, and is drawn from
	/// there, so that a view can be written down as a camera of its own.
	pub fn turned(&self, degrees: f64) -> Self {
		let mut turned = self.clone();

		if degrees == 0. {
			return turned;
		}

		let turn = DQuat::from_rotation_y(degrees.to_radians());
		let target = DVec3::from(self.target_m);
		turned.eye_m = kept(target + turn * (DVec3::from(self.eye_m) - target));
		turned.light.direction = kept(turn * DVec3::from(self.light.travel()));
		turned
	}

	/// The camera turned to look at `centre`, and moved along that line until a ball
	/// of `radius` metres there fills most of the picture. It looks from the side its
	/// eye is on already, so an eye above a floor stays above it.
	pub fn aimed(&self, centre: DVec3, radius: f64) -> Self {
		let aspect = f64::from(self.size[0]) / f64::from(self.size[1]);
		let half_y = self.fov_y_deg.to_radians() / 2.;
		let half_x = (half_y.tan() * aspect).atan();
		let distance = radius.max(DISTANCE_M[0]) / half_x.min(half_y).sin() * 1.1;
		let (eye, target) = (DVec3::from(self.eye_m), DVec3::from(self.target_m));
		// An eye in the very middle has no side of its own, so it backs away.
		let back = (eye - centre)
			.try_normalize()
			.unwrap_or_else(|| (eye - target).normalize());
		let mut aimed = self.clone();
		aimed.target_m = kept(centre);
		aimed.eye_m = kept(centre + back * distance);
		aimed
	}
}
