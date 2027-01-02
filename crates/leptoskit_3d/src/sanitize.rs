//! Bounds for ops from code the host does not trust, such as a Wasm guest,
//! and for the scenes and files they build. The host sanitizes every op
//! before applying it.

use crate::adaptation::Adaptation;
use crate::contact_shadows::ContactShadows;
use crate::local_exposure::LocalExposure;
use crate::protocol::*;

/// The largest encoded batch of ops, in bytes.
pub const MAX_BATCH_BYTES: usize = 1 << 20;
/// The most ops (or events, or hits) in one batch.
pub const MAX_OPS: usize = 16_384;
/// The longest part, clip, morph target, or bone name, in bytes.
pub const MAX_NAME_BYTES: usize = 256;
/// The longest asset path, in bytes.
pub const MAX_PATH_BYTES: usize = 1024;
/// The most scenes one app holds at once.
pub const MAX_SCENES: usize = 16;
/// The most nodes a scene holds; later spawns are ignored.
pub const MAX_NODES: usize = 4096;
/// The most assets one scene refers to at once.
pub const MAX_ASSETS: usize = 64;
/// The most raycasts answered per batch; later ones are answered empty.
pub const MAX_RAYCASTS_PER_BATCH: usize = 64;
/// The most hits one raycast reports.
pub const MAX_HITS: usize = 32;
/// The most events waiting for the guest; past it, the oldest are dropped.
pub const MAX_PENDING_EVENTS: usize = 1024;
/// The largest model file, in bytes.
pub const MAX_ASSET_BYTES: usize = 128 << 20;
/// The most vertices one model may decode to, across its meshes.
pub const MAX_ASSET_VERTICES: usize = 4 << 20;
/// The most indices one model may decode to.
pub const MAX_ASSET_INDICES: usize = 24 << 20;
/// The most nodes one model may have.
pub const MAX_ASSET_NODES: usize = 16_384;
/// The most joints one skin may have.
pub const MAX_JOINTS: usize = 256;
/// The most morph targets one mesh primitive may have.
pub const MAX_MORPH_TARGETS: usize = 64;
/// The most animation clips one model may have.
pub const MAX_CLIPS: usize = 1024;
/// The most keyframes one model's animations may hold, across channels.
pub const MAX_KEYFRAMES: usize = 8 << 20;
/// The widest or tallest texture, in pixels.
pub const MAX_TEXTURE_SIZE: u32 = 4096;
/// The largest coordinate, in metres, either way from the origin.
pub const MAX_COORDINATE: f32 = 1.0e6;
/// The largest scale factor, either way.
pub const MAX_SCALE: f32 = 1.0e4;
/// The fastest playback rate, either way.
pub const MAX_SPEED: f32 = 100.0;
/// The longest fade or ease, in seconds.
pub const MAX_FADE: f32 = 60.0;
/// The largest morph weight, either way.
pub const MAX_MORPH_WEIGHT: f32 = 16.0;
/// The brightest emissive strength or light intensity.
pub const MAX_INTENSITY: f32 = 1.0e5;
/// The brightest sun or sky, in lux: ten times the real one.
pub const MAX_ILLUMINANCE: f32 = 1.0e6;
/// The brightest a sky's colour may be, before its illuminance scales it.
pub const MAX_SKY_COLOR: f32 = 100.0;
/// Half the width of the narrowest and the widest sun, in radians.
pub const SUN_RADIUS: (f32, f32) = (1.0e-4, 0.5);
/// The widest sun that casts shadows, in degrees.
pub const MAX_SHADOW_SUN_WIDTH: f32 = 10.0;
/// The least a scene's haze lets one see, in metres.
pub const MIN_VISIBILITY: f32 = 1.0;
/// The darkest and brightest scenes a sky can be exposed for.
pub const EV100_RANGE: (f32, f32) = (-10.0, 24.0);
/// The strongest rim power.
pub const MAX_RIM_POWER: f32 = 64.0;
/// The largest exposure.
pub const MAX_EXPOSURE: f32 = 64.0;
/// The narrowest and widest vertical field of view, in radians.
pub const FOV_RANGE: (f32, f32) = (0.001_745, 3.124);
/// The nearest a camera's near plane may be, in metres.
pub const MIN_NEAR: f32 = 1.0e-4;
/// The farthest a camera's far plane may be, in metres.
pub const MAX_FAR: f32 = 1.0e7;
/// The fewest and most light bands of toon shading.
pub const TOON_BANDS: (u8, u8) = (2, 4);
/// The strongest toon highlight.
pub const MAX_SPECULAR: f32 = 4.0;
/// The widest ink line, in thousandths of the view's height.
pub const MAX_INK_WIDTH: f32 = 32.0;
/// The most a line may thicken on the side away from the light.
pub const MAX_SHADE_WEIGHT: f32 = 2.0;
/// The most times a second a line's wobble may be drawn afresh.
pub const MAX_BOIL: f32 = 30.0;
/// The heaviest weight a part's line may have.
pub const MAX_INK_WEIGHT: f32 = 8.0;
/// The densest object-space hatching, in lines per metre.
pub const MAX_HATCH_PER_M: f32 = 2000.0;
/// The steepest hatch duty growth with shadow depth.
pub const MAX_HATCH_GAIN: f32 = 4.0;
/// The narrowest hatch pitch, in device pixels, at which hatching may begin
/// fading to its mean tone.
pub const MIN_FADE_PX: f32 = 0.5;
/// The widest hatch pitch, in device pixels, at which hatching finishes
/// fading in.
pub const MAX_FADE_PX: f32 = 64.0;
/// The heaviest light-side line weight ceiling or drop in relief-print mode.
pub const MAX_SIDE_WEIGHT: f32 = 4.0;
/// The finest wobble noise grid, in cells per metre.
pub const MAX_WOBBLE_FREQUENCY: f32 = 128.0;
/// The most dynamic punctual lights in one scene.
pub const MAX_PUNCTUAL_LIGHTS: usize = 1024;
/// The widest Cascaded Shadow Map per cascade, in texels.
pub const MAX_CSM_RESOLUTION: u32 = 4096;
/// The narrowest Cascaded Shadow Map per cascade, in texels.
pub const MIN_CSM_RESOLUTION: u32 = 256;

/// The furthest from middle grey that a [`LiftCurve`](crate::LiftCurve) tells
/// apart, in stops. Half floats end sooner.
const MAX_STOPS: f32 = 20.0;
/// The most stops that local exposure changes anything by.
const MAX_LIFT: f32 = 8.0;
/// The most stops that an exposure adapts by, and the longest it takes, in seconds.
const MAX_ADAPTATION: f32 = 16.0;
const MAX_ADAPTATION_TIME: f32 = 60.0;
/// The furthest that contact shadows look, in metres.
const MAX_CONTACT: f32 = 5.0;
/// The least share of a picture's width that counts as surroundings.
const MIN_SURROUNDINGS: f32 = 0.005;

/// A finite value clamped to `[min, max]`; an infinity or NaN becomes the
/// bound closest to zero.
fn bounded(value: f32, min: f32, max: f32) -> f32 {
	if value.is_finite() {
		value.clamp(min, max)
	} else {
		0.0_f32.clamp(min, max)
	}
}

fn unit(value: f32) -> f32 {
	bounded(value, 0.0, 1.0)
}

fn coordinate(value: f32) -> f32 {
	bounded(value, -MAX_COORDINATE, MAX_COORDINATE)
}

fn coordinates<const N: usize>(values: [f32; N]) -> [f32; N] {
	values.map(coordinate)
}

fn color<const N: usize>(values: [f32; N]) -> [f32; N] {
	values.map(unit)
}

/// A unit-length vector, or `fallback` when `values` has no direction.
fn direction(values: [f32; 3], fallback: [f32; 3]) -> [f32; 3] {
	let values = coordinates(values);
	let length = values.iter().map(|value| value * value).sum::<f32>().sqrt();

	if length > 1.0e-12 && length.is_finite() {
		values.map(|value| value / length)
	} else {
		fallback
	}
}

/// Cuts `name` to `limit` bytes at a character boundary.
fn name(mut name: String, limit: usize) -> String {
	if name.len() > limit {
		let mut end = limit;

		while !name.is_char_boundary(end) {
			end -= 1;
		}

		name.truncate(end);
	}

	name
}

/// A finite matrix with every entry bounded, or the identity when it holds
/// a NaN or an infinity.
fn matrix(values: [f32; 16]) -> [f32; 16] {
	if values.iter().all(|value| value.is_finite()) {
		values.map(|value| value.clamp(-MAX_COORDINATE, MAX_COORDINATE))
	} else {
		let mut identity = [0.0; 16];

		for index in 0..4 {
			identity[index * 5] = 1.0;
		}

		identity
	}
}

impl Transform {
	/// Finite, with translation and scale bounded and a unit rotation (the
	/// identity when it has no length).
	#[must_use]
	pub fn sanitized(self) -> Self {
		let rotation = self.rotation.map(|value| bounded(value, -1.0e3, 1.0e3));
		let length = rotation
			.iter()
			.map(|value| value * value)
			.sum::<f32>()
			.sqrt();
		Self {
			translation: coordinates(self.translation),

			rotation: if length > 1.0e-12 {
				rotation.map(|value| value / length)
			} else {
				Self::IDENTITY.rotation
			},

			scale: self
				.scale
				.map(|value| bounded(value, -MAX_SCALE, MAX_SCALE)),
		}
	}
}

impl MaterialOverride {
	/// Colours between 0 and 1, strengths and powers bounded.
	#[must_use]
	pub fn sanitized(self) -> Self {
		Self {
			color: self.color.map(color),
			emissive: self.emissive.map(color),
			emissive_strength: self
				.emissive_strength
				.map(|value| bounded(value, 0.0, MAX_INTENSITY)),
			opacity: self.opacity.map(unit),
			rim: self.rim.map(|rim| Rim {
				color: color(rim.color),
				strength: bounded(rim.strength, 0.0, MAX_INTENSITY),
				power: bounded(rim.power, 0.0, MAX_RIM_POWER),
			}),
		}
	}
}

impl Light {
	/// A unit direction (straight down when it has none), colours between 0
	/// and 1, and bounded strengths.
	#[must_use]
	pub fn sanitized(self) -> Self {
		Self {
			direction: direction(self.direction, [0.0, -1.0, 0.0]),
			color: color(self.color),
			intensity: bounded(self.intensity, 0.0, MAX_INTENSITY),
			ambient: bounded(self.ambient, 0.0, MAX_INTENSITY),
			shadow: unit(self.shadow),
			camera_space: self.camera_space,
		}
	}
}

impl Print {
	/// Ordered band thresholds, colours between 0 and 1, and every hatching,
	/// knockout, and light-side weight value within its limit.
	#[must_use]
	pub fn sanitized(self) -> Self {
		let t_lit = bounded(self.t_lit, -1.0, 1.0);
		let t_deep = bounded(self.t_deep, -1.0, t_lit);
		let t_cross = bounded(self.t_cross, -2.0, t_deep);
		let fade_lo = bounded(self.fade_px[0], MIN_FADE_PX, MAX_FADE_PX);
		let fade_hi = bounded(self.fade_px[1], fade_lo, MAX_FADE_PX);
		let side_from = bounded(self.side_from, -1.0, 1.0);
		let side_to = bounded(self.side_to, side_from, 1.0);

		Self {
			t_lit,
			t_deep,
			t_cross,
			rim: unit(self.rim),
			paper: color(self.paper),
			knockout_width: bounded(self.knockout_width, 0.0, MAX_INK_WIDTH),
			hatch_per_m: bounded(self.hatch_per_m, 0.0, MAX_HATCH_PER_M),
			hatch_gain: bounded(self.hatch_gain, 0.0, MAX_HATCH_GAIN),
			hatch_max: unit(self.hatch_max),
			cross_duty: unit(self.cross_duty),
			fade_px: [fade_lo, fade_hi],
			side_heavy: bounded(self.side_heavy, 0.0, MAX_SIDE_WEIGHT),
			side_drop: bounded(self.side_drop, 0.0, MAX_SIDE_WEIGHT),
			side_from,
			side_to,
			wobble_frequency: bounded(self.wobble_frequency, 0.0, MAX_WOBBLE_FREQUENCY),
		}
	}
}

impl PrintOverride {
	/// Colours between 0 and 1, hatching, specular, and line weights bounded,
	/// and the boil slot reduced modulo 3.
	#[must_use]
	pub fn sanitized(self) -> Self {
		Self {
			lit: self.lit.map(color),
			shade: self.shade.map(color),
			deep: self.deep.map(color),
			spot: self.spot.map(color),
			mode: self.mode,
			hatch_min: self.hatch_min.map(unit),
			hatch_per_m: self
				.hatch_per_m
				.map(|density| bounded(density, 0.0, MAX_HATCH_PER_M)),
			cross_hatch: self.cross_hatch,
			specular: self.specular.map(unit),
			rim: self.rim,
			ink_weight: self
				.ink_weight
				.map(|weight| bounded(weight, 0.0, MAX_INK_WEIGHT)),
			knockout: self.knockout,
			boil_step: self.boil_step.map(|step| step % 3),
		}
	}
}

impl Style {
	/// Toon bands from 2 to 4, colours between 0 and 1, and every strength,
	/// width, and rate within its limit.
	#[must_use]
	pub fn sanitized(self) -> Self {
		Self {
			shading: match self.shading {
				Shading::Pbr => Shading::Pbr,
				Shading::Toon(toon) => Shading::Toon(Toon {
					bands: toon.bands.clamp(TOON_BANDS.0, TOON_BANDS.1),
					softness: unit(toon.softness),
					shade: color(toon.shade),
					specular: bounded(toon.specular, 0.0, MAX_SPECULAR),
					hatch: unit(toon.hatch),
				}),
				Shading::Print(print) => Shading::Print(print.sanitized()),
			},

			ink: self.ink.map(|ink| Ink {
				color: color(ink.color),
				width: bounded(ink.width, 0.0, MAX_INK_WIDTH),
				facing: unit(ink.facing),
				shade_weight: bounded(ink.shade_weight, 0.0, MAX_SHADE_WEIGHT),
				wobble: unit(ink.wobble),
				boil: bounded(ink.boil, 0.0, MAX_BOIL),
				seed: ink.seed,
			}),
		}
	}
}

impl PartInk {
	/// A weight from 0 to [`MAX_INK_WEIGHT`] and a colour between 0 and 1.
	#[must_use]
	pub fn sanitized(self) -> Self {
		Self {
			weight: self
				.weight
				.map(|weight| bounded(weight, 0.0, MAX_INK_WEIGHT)),
			color: self.color.map(color),
		}
	}
}

impl Op {
	/// The op with every number finite and bounded and every name within its
	/// limit, so applying it cannot make the host allocate or loop without
	/// limit.
	#[must_use]
	#[allow(clippy::too_many_lines)]
	pub fn sanitized(self) -> Self {
		match self {
			Self::LoadAsset { asset, path } => Self::LoadAsset {
				asset,
				path: name(path, MAX_PATH_BYTES),
			},
			Self::SetTransform { node, transform } => Self::SetTransform {
				node,
				transform: transform.sanitized(),
			},
			Self::EaseTransform {
				node,
				transform,
				seconds,
				easing,
			} => Self::EaseTransform {
				node,
				transform: transform.sanitized(),
				seconds: bounded(seconds, 0.0, MAX_FADE),
				easing,
			},
			Self::SetPartVisible {
				node,
				part,
				visible,
			} => Self::SetPartVisible {
				node,
				part: name(part, MAX_NAME_BYTES),
				visible,
			},
			Self::SetPartOffset {
				node,
				part,
				offset,
				seconds,
			} => Self::SetPartOffset {
				node,
				part: name(part, MAX_NAME_BYTES),
				offset: offset.sanitized(),
				seconds: bounded(seconds, 0.0, MAX_FADE),
			},
			Self::Play { node, play } => Self::Play {
				node,
				play: Play {
					clip: name(play.clip, MAX_NAME_BYTES),
					speed: bounded(play.speed, -MAX_SPEED, MAX_SPEED),
					mode: play.mode,
					fade: bounded(play.fade, 0.0, MAX_FADE),
					fade_easing: play.fade_easing,
					phase: play.phase.map(unit),
				},
			},
			Self::Stop { node, fade } => Self::Stop {
				node,
				fade: bounded(fade, 0.0, MAX_FADE),
			},
			Self::SetMorphWeight {
				node,
				part,
				target,
				weight,
			} => Self::SetMorphWeight {
				node,
				part: part.map(|part| name(part, MAX_NAME_BYTES)),
				target: name(target, MAX_NAME_BYTES),
				weight: bounded(weight, -MAX_MORPH_WEIGHT, MAX_MORPH_WEIGHT),
			},
			Self::SetBlend { node, part, blend } => Self::SetBlend {
				node,
				part: part.map(|part| name(part, MAX_NAME_BYTES)),
				blend,
			},
			Self::SetWetness {
				node,
				part,
				wetness,
			} => Self::SetWetness {
				node,
				part: part.map(|part| name(part, MAX_NAME_BYTES)),
				wetness: unit(wetness),
			},
			Self::SetMaterial {
				node,
				part,
				material,
			} => Self::SetMaterial {
				node,
				part: part.map(|part| name(part, MAX_NAME_BYTES)),
				material: material.sanitized(),
			},
			Self::SetStyle(style) => Self::SetStyle(style.sanitized()),
			Self::SetInk { node, part, ink } => Self::SetInk {
				node,
				part: part.map(|part| name(part, MAX_NAME_BYTES)),
				ink: ink.sanitized(),
			},
			Self::SetPrint {
				node,
				target,
				print,
			} => Self::SetPrint {
				node,
				target: match target {
					PrintTarget::All => PrintTarget::All,
					PrintTarget::Part(part) => PrintTarget::Part(name(part, MAX_NAME_BYTES)),
					PrintTarget::Material(material) => {
						PrintTarget::Material(name(material, MAX_NAME_BYTES))
					}
				},

				print: print.sanitized(),
			},
			Self::Attach { node, target, bone } => Self::Attach {
				node,
				target,
				bone: name(bone, MAX_NAME_BYTES),
			},
			Self::SetCamera {
				transform,
				fov_y,
				near,
				far,
			} => {
				let near = bounded(near, MIN_NEAR, MAX_FAR / 2.0);
				Self::SetCamera {
					transform: transform.sanitized(),

					fov_y: if fov_y.is_finite() {
						fov_y.clamp(FOV_RANGE.0, FOV_RANGE.1)
					} else {
						1.0
					},

					near,

					far: if far.is_finite() {
						far.clamp(near * 2.0, MAX_FAR)
					} else {
						MAX_FAR
					},
				}
			}
			Self::SetCameraMatrices { view, projection } => Self::SetCameraMatrices {
				view: matrix(view),
				projection: matrix(projection),
			},
			Self::SetLight(light) => Self::SetLight(light.sanitized()),
			Self::SetBackdrop(Backdrop::Color(value)) => {
				Self::SetBackdrop(Backdrop::Color(color(value)))
			}
			Self::SetExposure(exposure) => Self::SetExposure(bounded(exposure, 0.0, MAX_EXPOSURE)),
			Self::Raycast {
				request,
				origin,
				direction: towards,
				max_distance,
			} => Self::Raycast {
				request,
				origin: coordinates(origin),
				direction: direction(towards, [0.0, 0.0, -1.0]),
				max_distance: bounded(max_distance, 0.0, MAX_FAR),
			},
			Self::RaycastScreen { request, x, y } => Self::RaycastScreen {
				request,
				x: unit(x),
				y: unit(y),
			},
			Self::SetPostProcess(cfg) => Self::SetPostProcess(cfg.sanitized()),
			Self::SetPunctualLights(mut lights) => {
				lights.truncate(MAX_PUNCTUAL_LIGHTS);
				for light in &mut lights {
					*light = light.sanitized();
				}

				Self::SetPunctualLights(lights)
			}
			Self::SetShadows(cfg) => Self::SetShadows(cfg.sanitized()),
			Self::SetEnvironmentProbe(probe) => {
				Self::SetEnvironmentProbe(probe.map(EnvironmentProbe::sanitized))
			}
			Self::SetSky(sky) => Self::SetSky(sky.map(Sky::sanitized)),
			op @ (Self::UnloadAsset { .. }
			| Self::Spawn { .. }
			| Self::Remove { .. }
			| Self::SetVisible { .. }
			| Self::SetShadow { .. }
			| Self::SetBackdrop(_)) => op,
		}
	}
}

impl Sky {
	/// A unit direction, and brightness, colours, and distances that a half
	/// float can hold once exposed.
	#[must_use]
	pub fn sanitized(self) -> Self {
		let light = |value| bounded(value, 0.0, MAX_ILLUMINANCE);
		let sky_color = |values: [f32; 3]| values.map(|value| bounded(value, 0.0, MAX_SKY_COLOR));

		Self {
			toward_sun: direction(self.toward_sun, [0.0, 1.0, 0.0]),
			sun_radius: bounded(self.sun_radius, SUN_RADIUS.0, SUN_RADIUS.1),
			sun_illuminance: self.sun_illuminance.map(light),
			sky_illuminance: light(self.sky_illuminance),
			zenith: sky_color(self.zenith),
			horizon: sky_color(self.horizon),
			zenith_height: bounded(self.zenith_height, 0.01, 1.0),
			cloud: sky_color(self.cloud),
			blend: unit(self.blend),
			glow: sky_color(self.glow),
			ground: color(self.ground),
			visibility: if self.visibility.is_nan() {
				f32::INFINITY
			} else {
				self.visibility.max(MIN_VISIBILITY)
			},
			haze_start: bounded(self.haze_start, 0.0, MAX_COORDINATE),
			haze_light: unit(self.haze_light),
			ev100: bounded(self.ev100, EV100_RANGE.0, EV100_RANGE.1),
		}
	}
}

impl PostProcessConfig {
	/// Bounds bloom, auto-exposure, and tonemap parameters to safe GPU values.
	#[must_use]
	pub fn sanitized(self) -> Self {
		let min_ev = bounded(self.auto_exposure.min_ev, -16.0, 16.0);
		let max_ev = bounded(self.auto_exposure.max_ev, min_ev + 0.1, 20.0);
		Self {
			hdr: self.hdr,
			tonemap: self.tonemap,
			anti_aliasing: self.anti_aliasing,
			local_exposure: self.local_exposure.map(LocalExposure::sanitized),
			contact_shadows: self.contact_shadows.map(ContactShadows::sanitized),
			adaptation: self.adaptation.map(Adaptation::sanitized),
			bloom: BloomConfig {
				enabled: self.bloom.enabled,
				threshold: bounded(self.bloom.threshold, 0.0, MAX_INTENSITY),
				soft_knee: unit(self.bloom.soft_knee),
				intensity: bounded(self.bloom.intensity, 0.0, 8.0),
				mip_count: self.bloom.mip_count.clamp(1, 6),
			},
			auto_exposure: AutoExposureConfig {
				enabled: self.auto_exposure.enabled,
				min_ev,
				max_ev,
				adaptation_speed_up: bounded(self.auto_exposure.adaptation_speed_up, 0.05, 50.0),
				adaptation_speed_down: bounded(
					self.auto_exposure.adaptation_speed_down,
					0.05,
					50.0,
				),
				key_value: bounded(self.auto_exposure.key_value, 0.01, 2.0),
			},
		}
	}
}

impl Adaptation {
	/// Bounds every number. A band that ends below its start has no width.
	#[must_use]
	pub fn sanitized(self) -> Self {
		let dark = bounded(self.band[0], -MAX_STOPS, MAX_STOPS);
		Self {
			band: [dark, bounded(self.band[1], dark, MAX_STOPS)],
			follow: unit(self.follow),
			limits: [
				bounded(self.limits[0], -MAX_ADAPTATION, 0.0),
				bounded(self.limits[1], 0.0, MAX_ADAPTATION),
			],
			opening: bounded(self.opening, 0.0, MAX_ADAPTATION_TIME),
			closing: bounded(self.closing, 0.0, MAX_ADAPTATION_TIME),
			point: self
				.point
				.map(|point| point.map(|value| bounded(value, -MAX_COORDINATE, MAX_COORDINATE))),
			point_share: unit(self.point_share),
		}
	}
}

impl ContactShadows {
	/// Bounds both distances. The passes look no further than a few hundred
	/// pixels, so more than this would only make them miss what is near.
	#[must_use]
	pub fn sanitized(self) -> Self {
		Self {
			sky: bounded(self.sky, 0.0, MAX_CONTACT),
			sun: bounded(self.sun, 0.0, MAX_CONTACT),
		}
	}
}

impl LocalExposure {
	/// Bounds every number, and puts the curve's points in order.
	#[must_use]
	pub fn sanitized(self) -> Self {
		Self {
			lift: self.lift.map(|[stop, lift]| {
				[
					bounded(stop, -MAX_STOPS, MAX_STOPS),
					bounded(lift, -MAX_LIFT, MAX_LIFT),
				]
			}),
			limits: [
				bounded(self.limits[0], -MAX_LIFT, 0.0),
				bounded(self.limits[1], 0.0, MAX_LIFT),
			],
			detail: bounded(self.detail, -1.0, MAX_LIFT),
			radius: bounded(self.radius, MIN_SURROUNDINGS, 0.5),
			edge: bounded(self.edge, 0.05, MAX_STOPS),
		}
	}
}

impl PunctualLight {
	/// Bounds position, unit direction, cone angles, color, intensity, and range.
	#[must_use]
	pub fn sanitized(self) -> Self {
		let kind = match self.kind {
			PunctualLightKind::Point => PunctualLightKind::Point,
			PunctualLightKind::Spot {
				inner_cone,
				outer_cone,
			} => {
				let outer = bounded(outer_cone, 0.01, std::f32::consts::FRAC_PI_2 - 0.01);
				let inner = bounded(inner_cone, 0.0, outer);
				PunctualLightKind::Spot {
					inner_cone: inner,
					outer_cone: outer,
				}
			}
			PunctualLightKind::AreaRect { width, height } => PunctualLightKind::AreaRect {
				width: bounded(width, 0.01, 1000.0),
				height: bounded(height, 0.01, 1000.0),
			},
		};

		Self {
			kind,
			position: coordinates(self.position),
			direction: direction(self.direction, [0.0, -1.0, 0.0]),
			color: self.color.map(|c| bounded(c, 0.0, 100.0)),
			intensity: bounded(self.intensity, 0.0, MAX_INTENSITY),
			range: bounded(self.range, 0.05, MAX_FAR),
			casts_shadow: self.casts_shadow,
		}
	}
}

impl ShadowConfig {
	/// Bounds cascade count, texture resolution, split lambda, and biases.
	#[must_use]
	pub fn sanitized(self) -> Self {
		let resolution = self
			.resolution
			.clamp(MIN_CSM_RESOLUTION, MAX_CSM_RESOLUTION)
			.next_multiple_of(MIN_CSM_RESOLUTION);
		Self {
			enabled: self.enabled,
			cascades: self.cascades.clamp(1, 4),
			resolution,
			max_distance: bounded(self.max_distance, 1.0, MAX_FAR),
			split_lambda: unit(self.split_lambda),
			depth_bias: bounded(self.depth_bias, 0.0, 0.05),
			normal_bias: bounded(self.normal_bias, 0.0, 1.0),
			pcf_radius: bounded(self.pcf_radius, 0.0, 8.0),
			sun_width: bounded(self.sun_width, 0.0, MAX_SHADOW_SUN_WIDTH),
		}
	}
}

impl EnvironmentProbe {
	/// Bounds spherical-harmonic irradiance coefficients and intensity to finite values.
	#[must_use]
	pub fn sanitized(self) -> Self {
		let mut sh = [[0.0_f32; 3]; 9];

		for (dst, src) in sh.iter_mut().zip(self.sh.iter()) {
			*dst = src.map(|c| bounded(c, -MAX_INTENSITY, MAX_INTENSITY));
		}

		Self {
			sh,
			intensity: bounded(self.intensity, 0.0, MAX_EXPOSURE),
		}
	}
}

/// Whether `path` is a safe relative asset path: not empty, no leading `/`,
/// no `\`, no NUL, no `.` or `..` segment, and no `:` (which Windows reads as
/// a drive or a stream).
pub fn is_safe_asset_path(path: &str) -> bool {
	!path.is_empty()
		&& path.len() <= MAX_PATH_BYTES
		&& !path.starts_with('/')
		&& !path.contains(['\\', '\0', ':'])
		&& path
			.split('/')
			.all(|segment| !segment.is_empty() && segment != "." && segment != "..")
}
