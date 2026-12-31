//! The ops a guest sends to its host's scene, the events it gets back, and
//! their compact binary form.
//!
//! The host owns the scene. A guest never holds GPU objects or meshes: it
//! names nodes and assets with ids it picks, sends ops that change them, and
//! learns what happened from events. Ids are the guest's own, so a batch can
//! spawn a node and animate it without waiting for a reply.
//!
//! Every batch is little endian:
//!
//! ```text
//! batch  = "LK3D" version:u8 count:u32 op{count}
//! events = "LK3E" version:u8 count:u32 event{count}
//! str    = length:u16 utf8
//! opt<T> = 0 | 1 T
//! ```
//!
//! [`decode_ops`] and [`decode_events`] reject anything malformed: an unknown
//! tag, a string that is not UTF-8 or is longer than its limit, a count past
//! [`MAX_OPS`](crate::MAX_OPS), or bytes left over. Decoding does not bound
//! the values; [`Op::sanitized`] does that, and the host applies it to every
//! op.

use std::fmt;

use crate::adaptation::Adaptation;
use crate::contact_shadows::ContactShadows;
use crate::local_exposure::LiftCurve;
use crate::local_exposure::LocalExposure;
use crate::local_exposure::MAX_LIFT_POINTS;

/// The first bytes of an encoded batch of ops.
pub const OPS_MAGIC: &[u8; 4] = b"LK3D";
/// The first bytes of an encoded batch of events.
pub const EVENTS_MAGIC: &[u8; 4] = b"LK3E";
/// The version of the binary form this crate writes and reads.
///
/// Additive op tags (`23`: [`Op::SetStyle`], `24`: [`Op::SetInk`], `25`:
/// [`Op::EaseTransform`], `26`: [`Op::Play`] with non-default `fade_easing` or
/// `phase`, `27`: [`Op::SetStyle`] with [`Shading::Print`], `28`:
/// [`Op::SetPrint`], `29`: [`Op::SetLight`] with `camera_space: true`) keep
/// `VERSION = 1`: batches that avoid them encode byte for byte as before and
/// remain compatible with older v1 hosts, while any batch containing tags
/// `23..=29` requires a matching host/renderer version (an older v1 host
/// rejects the whole batch with `DecodeError("an unknown op")`).
pub const VERSION: u8 = 1;

macro_rules! id {
	($(#[$doc:meta])* $name:ident) => {
		$(#[$doc])*
		#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
		pub struct $name(pub u32);

		impl fmt::Display for $name {
			fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
				self.0.fmt(formatter)
			}
		}
	};
}

id!(
	/// A scene, chosen by the guest. A `Scene3d` view shows the scene with its
	/// id.
	SceneId
);
id!(
	/// A node in a scene: a model instance or an empty group, chosen by the
	/// guest.
	NodeId
);
id!(
	/// A loaded model file, chosen by the guest.
	AssetId
);
id!(
	/// Pairs a raycast with the event that answers it.
	RequestId
);

/// A node's place relative to its parent: translate, then rotate, then scale,
/// as glTF composes them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
	/// Metres along x, y (up), and z (towards the viewer).
	pub translation: [f32; 3],
	/// A unit quaternion, `[x, y, z, w]`.
	pub rotation: [f32; 4],
	/// A factor per axis.
	pub scale: [f32; 3],
}

impl Default for Transform {
	fn default() -> Self {
		Self::IDENTITY
	}
}

impl Transform {
	/// No translation, rotation, or scale.
	pub const IDENTITY: Self = Self {
		translation: [0.0; 3],
		rotation: [0.0, 0.0, 0.0, 1.0],
		scale: [1.0; 3],
	};

	/// A translation alone.
	pub const fn from_translation(x: f32, y: f32, z: f32) -> Self {
		Self {
			translation: [x, y, z],
			..Self::IDENTITY
		}
	}

	/// The same transform turned `radians` about the vertical axis,
	/// replacing its rotation.
	#[must_use]
	pub fn with_yaw(self, radians: f32) -> Self {
		let (sin, cos) = (radians * 0.5).sin_cos();
		Self {
			rotation: [0.0, sin, 0.0, cos],
			..self
		}
	}

	/// The same transform with its rotation replaced by `[x, y, z, w]`.
	#[must_use]
	pub fn with_rotation(self, rotation: [f32; 4]) -> Self {
		Self { rotation, ..self }
	}

	/// The same transform scaled evenly by `scale`, replacing its scale.
	#[must_use]
	pub fn with_scale(self, scale: f32) -> Self {
		Self {
			scale: [scale; 3],
			..self
		}
	}
}

/// What an animation clip does when it reaches its end.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum LoopMode {
	/// Plays once and holds its last pose. An
	/// [`Event::AnimationFinished`] follows.
	Once,
	/// Starts again from the beginning.
	#[default]
	Loop,
	/// Plays forwards, then backwards, and again.
	PingPong,
}

/// How something moves from where it is to where it is going: how far along
/// the way it is at each moment of the time it takes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Easing {
	/// At a steady rate.
	#[default]
	Linear,
	/// Slow to start and slow to settle: smoothstep, `3t² − 2t³`.
	Smooth,
	/// Slow to start, then faster: `t³`.
	In,
	/// Quick to start, then settling: `1 − (1 − t)³`.
	Out,
}

impl Easing {
	/// How far along the way something is, from 0 to 1, when `t` of its time
	/// has passed, also from 0 to 1. Outside that, `t` is clamped (and `NaN`
	/// maps to 0).
	pub fn apply(self, t: f32) -> f32 {
		let t = if t.is_nan() { 0.0 } else { t.clamp(0.0, 1.0) };

		match self {
			Self::Linear => t,
			Self::Smooth => t * t * (3.0 - 2.0 * t),
			Self::In => t * t * t,
			Self::Out => {
				let rest = 1.0 - t;
				1.0 - rest * rest * rest
			}
		}
	}
}

/// Starts an animation clip on a model instance.
#[derive(Clone, Debug, PartialEq)]
pub struct Play {
	/// The clip's name in the model file.
	pub clip: String,
	/// Playback rate: 1 is as authored, 0.5 half speed, -1 backwards.
	pub speed: f32,
	/// What happens at the clip's end.
	pub mode: LoopMode,
	/// Seconds over which the clip fades in while the one playing fades out.
	/// Zero cuts straight to it.
	pub fade: f32,
	/// How the crossfade moves from the clip playing to this one. The
	/// default, [`Easing::Linear`], blends at a steady rate;
	/// [`Easing::Smooth`] eases out of the old clip and into the new.
	pub fade_easing: Easing,
	/// Where the clip starts, as a fraction of its duration from 0, its
	/// first frame, to 1, its last (which a looping clip shows as its first).
	/// `None`, the default, starts at its first frame, or at its last for a
	/// clip played backwards once. Instances playing one clip at different
	/// phases keep a crowd from moving in step.
	pub phase: Option<f32>,
}

impl Play {
	/// The clip at its authored speed, looping, cut in without a fade.
	pub fn new(clip: impl Into<String>) -> Self {
		Self {
			clip: clip.into(),
			speed: 1.0,
			mode: LoopMode::Loop,
			fade: 0.0,
			fade_easing: Easing::Linear,
			phase: None,
		}
	}

	/// Plays at `speed` times the authored rate.
	#[must_use]
	pub fn speed(mut self, speed: f32) -> Self {
		self.speed = speed;
		self
	}

	/// Sets what happens at the clip's end.
	#[must_use]
	pub fn mode(mut self, mode: LoopMode) -> Self {
		self.mode = mode;
		self
	}

	/// Plays once and holds the last pose.
	#[must_use]
	pub fn once(self) -> Self {
		self.mode(LoopMode::Once)
	}

	/// Crossfades from the clip playing over `seconds`.
	#[must_use]
	pub fn fade(mut self, seconds: f32) -> Self {
		self.fade = seconds;
		self
	}

	/// Moves the crossfade along `easing` instead of at a steady rate.
	#[must_use]
	pub fn fade_easing(mut self, easing: Easing) -> Self {
		self.fade_easing = easing;
		self
	}

	/// Starts the clip `phase` of the way through, from 0 (its first frame)
	/// to 1 (its last).
	#[must_use]
	pub fn phase(mut self, phase: f32) -> Self {
		self.phase = Some(phase);
		self
	}
}

/// A Fresnel rim: a glow along the silhouette, strongest where the surface
/// turns away from the viewer. Cheap, and it reads well over a camera image.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rim {
	/// Linear RGB, each from 0 to 1.
	pub color: [f32; 3],
	/// How bright the rim is; 0 turns it off.
	pub strength: f32,
	/// How tight the rim hugs the silhouette; higher is thinner.
	pub power: f32,
}

/// Changes to a model's materials, applied on top of what the file says.
/// A field left `None` keeps its current value.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MaterialOverride {
	/// Multiplies the base colour, RGBA in linear light.
	pub color: Option<[f32; 4]>,
	/// Replaces the emissive colour, linear RGB.
	pub emissive: Option<[f32; 3]>,
	/// Multiplies the emissive colour, as `KHR_materials_emissive_strength`
	/// does.
	pub emissive_strength: Option<f32>,
	/// Multiplies alpha. Below 1 the part draws with the transparent parts,
	/// sorted back to front.
	pub opacity: Option<f32>,
	/// A Fresnel rim.
	pub rim: Option<Rim>,
}

/// How a part's colour meets what is drawn behind it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blend {
	/// It covers what is behind it, as much as its opacity says.
	#[default]
	Normal,
	/// It adds its light to what is behind it, scaled by its opacity, and
	/// covers nothing: a glow, a flash, a spark, a beam. Black adds nothing.
	/// It draws with the transparent parts and hides nothing behind it.
	Additive,
}

/// How a scene's lit surfaces take the light.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shading {
	/// Physically based, as the model's materials describe them: smooth
	/// gradients and the environment's reflections.
	#[default]
	Pbr,
	/// Cartoon shading: the light falls in a few flat bands.
	Toon(Toon),
	/// Relief-print shading: three bands with exact un-tonemapped colours
	/// per surface and edges blended over about a pixel, object-space
	/// hatching and cross-hatching, turning-edge paper specular, backlit spot
	/// rim, light-side ink weighting, and an optional outer paper knockout.
	Print(Print),
}

/// Relief-print shading parameters: band thresholds, hatching, paper
/// colour, outer knockout width, and light-side ink weight curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Print {
	/// `N·L` threshold at or above which a surface prints its `lit` colour,
	/// from -1 to 1.
	pub t_lit: f32,
	/// `N·L` threshold below which a surface prints its `deep` colour (and
	/// hatches), from -1 to `t_lit`. Between `t_deep` and `t_lit` it prints
	/// `shade`.
	pub t_deep: f32,
	/// `N·L` threshold below which cross-hatching is added, from -2 to
	/// `t_deep`. `N·L` never falls below -1, so values at or below -1
	/// disable cross-hatching.
	pub t_cross: f32,
	/// Backlit rim threshold: prints `spot` where `N·V < rim` and
	/// `N·L < 0.05`, from 0 (off) to 1.
	pub rim: f32,
	/// Bare paper colour in linear RGB, used for turning-edge specular
	/// highlights and the outer paper knockout.
	pub paper: [f32; 3],
	/// Outer paper knockout width around each figure's silhouette, in
	/// thousandths of the view's height outside the key line, from 0 (off)
	/// to [`MAX_INK_WIDTH`](crate::MAX_INK_WIDTH). Up to 255 figures in view
	/// separate from one another; past that, some share a stencil reference
	/// and draw no paper between them.
	pub knockout_width: f32,
	/// Default object-space hatch lines per metre, from 0 (off) to
	/// [`MAX_HATCH_PER_M`](crate::MAX_HATCH_PER_M). Overridable per figure
	/// or part via [`PrintOverride::hatch_per_m`].
	pub hatch_per_m: f32,
	/// How fast primary hatch duty thickens deeper into shadow:
	/// `duty = min(hatch_max, hatch_min + hatch_gain * (t_deep - N·L))`,
	/// from 0 to [`MAX_HATCH_GAIN`](crate::MAX_HATCH_GAIN).
	pub hatch_gain: f32,
	/// Maximum primary hatch ink coverage, from 0 to 1.
	pub hatch_max: f32,
	/// Constant cross-hatch ink coverage (at 1.1× the primary density),
	/// from 0 to 1.
	pub cross_duty: f32,
	/// Device-pixel pitch range `[lo, hi]` over which hatching fades
	/// smoothly to its mean tone so distant surfaces never moiré, from
	/// [`MIN_FADE_PX`](crate::MIN_FADE_PX) to
	/// [`MAX_FADE_PX`](crate::MAX_FADE_PX) with `lo <= hi`.
	pub fade_px: [f32; 2],
	/// Light-side line weight ceiling (shadow side):
	/// `side = side_heavy - side_drop * smoothstep(side_from, side_to, N·L)`,
	/// from 0 to [`MAX_SIDE_WEIGHT`](crate::MAX_SIDE_WEIGHT).
	pub side_heavy: f32,
	/// Light-side line weight drop from shadow to lit side, from 0 to
	/// [`MAX_SIDE_WEIGHT`](crate::MAX_SIDE_WEIGHT).
	pub side_drop: f32,
	/// Lower `N·L` edge of the light-side weight smoothstep, from -1 to 1.
	pub side_from: f32,
	/// Upper `N·L` edge of the light-side weight smoothstep, from `side_from`
	/// to 1.
	pub side_to: f32,
	/// Wobble noise cells per metre of rest-pose space, from 0 to
	/// [`MAX_WOBBLE_FREQUENCY`](crate::MAX_WOBBLE_FREQUENCY).
	pub wobble_frequency: f32,
}

impl Default for Print {
	fn default() -> Self {
		Self {
			t_lit: 0.30,
			t_deep: -0.10,
			t_cross: -0.55,
			rim: 0.30,
			paper: [0.8388, 0.7682, 0.6240],
			knockout_width: 2.07,
			hatch_per_m: 35.0,
			hatch_gain: 0.55,
			hatch_max: 0.55,
			cross_duty: 0.30,
			fade_px: [2.5, 4.0],
			side_heavy: 1.30,
			side_drop: 0.62,
			side_from: -0.35,
			side_to: 0.75,
			wobble_frequency: 5.0,
		}
	}
}

/// How a surface shades in [`Shading::Print`] mode.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PrintMode {
	/// Three bands (`lit`, `shade`, `deep`) with edges blended over about a
	/// pixel, optional hatching, turning-edge paper specular, and backlit
	/// spot rim.
	#[default]
	Banded,
	/// Exact un-tonemapped `lit` colour, with no bands, hatching, specular,
	/// or rim.
	Flat,
}

/// Which primitives of a model instance [`Op::SetPrint`] applies to.
///
/// When multiple targets match a primitive, [`PrintTarget::Part`] takes
/// precedence over [`PrintTarget::Material`], which takes precedence over
/// [`PrintTarget::All`], field by field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PrintTarget {
	/// The whole node subtree.
	All,
	/// A named glTF node and everything under it.
	Part(String),
	/// Primitives whose glTF material is named this, or whose name before
	/// its first `.` is: `Material("cloth")` matches `cloth`, `cloth.001`
	/// and `cloth.002`, while `Material("cloth.001")` matches `cloth.001`
	/// alone and wins over `Material("cloth")` there, field by field.
	Material(String),
}

/// Per-node, per-part, or per-material overrides for [`Shading::Print`].
/// A field left `None` inherits from broader targets or its default.
///
/// Print colours a surface from its material's base colour factor times its
/// part's colour ([`MaterialOverride::color`]) alone. It reads no texture
/// but the alpha of a cutout or a blend, no vertex colour (`COLOR_0`) but
/// its alpha, and no emissive, so a textured model prints in its factor's
/// colour until its palette is set here.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PrintOverride {
	/// Lit band colour (or flat colour in [`PrintMode::Flat`]), linear RGB,
	/// output without exposure or tonemapping. Defaults to the base colour
	/// factor times the part's colour.
	pub lit: Option<[f32; 3]>,
	/// Shade band colour, linear RGB, output without exposure or tonemapping.
	/// Defaults to `lit` × 0.65.
	pub shade: Option<[f32; 3]>,
	/// Deep band colour, linear RGB, output without exposure or tonemapping.
	/// Defaults to `lit` × 0.35.
	pub deep: Option<[f32; 3]>,
	/// Spot colour for the backlit rim, linear RGB.
	pub spot: Option<[f32; 3]>,
	/// Banded or flat shading. Defaults to [`PrintMode::Flat`] on unlit
	/// materials (`KHR_materials_unlit`) and [`PrintMode::Banded`] on the
	/// rest.
	pub mode: Option<PrintMode>,
	/// Minimum primary hatch duty, from 0 (no hatch) to 1.
	pub hatch_min: Option<f32>,
	/// Per-figure or per-part hatch density in lines per metre, from 0 to
	/// [`MAX_HATCH_PER_M`](crate::MAX_HATCH_PER_M); `None` inherits
	/// [`Print::hatch_per_m`].
	pub hatch_per_m: Option<f32>,
	/// Whether to draw the secondary cross-hatch below `t_cross`.
	pub cross_hatch: Option<bool>,
	/// Turning-edge paper specular `N·H` threshold, from 0 (off) to 1.
	pub specular: Option<f32>,
	/// Whether to draw the backlit spot rim.
	pub rim: Option<bool>,
	/// Outline weight multiplier on this target, from 0 (no line) to
	/// [`MAX_INK_WEIGHT`](crate::MAX_INK_WEIGHT).
	pub ink_weight: Option<f32>,
	/// Whether this target contributes to the outer paper knockout
	/// silhouette (defaults to `true` on opaque primitives).
	pub knockout: Option<bool>,
	/// Stepped boil slot (0, 1, or 2 — modulo 3), allowing individual
	/// figures to boil without boiling static figures in the same scene.
	pub boil_step: Option<u8>,
}

/// Banded "toon" shading, the flat light and shade of a drawing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Toon {
	/// How many flat bands the light falls into, from 2 to 4.
	pub bands: u8,
	/// How soft the edge between two bands is, from 0 (as crisp as the pixels
	/// allow) to 1 (blended across a whole band).
	pub softness: f32,
	/// Multiplies the base colour in the darkest band, linear RGB, each from
	/// 0 to 1: a coloured shade, such as a cool violet, rather than black.
	/// The bands between blend from it to full light.
	pub shade: [f32; 3],
	/// The strength of a hard-edged highlight, from 0 (none) to 4; 1 is
	/// natural. Rough surfaces get a wider, fainter one.
	pub specular: f32,
	/// The strength of ink hatching in the darkest band, from 0 (none) to 1.
	/// The lines are fixed to the model's surface, drawn in its ink, and fade
	/// where they would be too fine to see; a part without a line has none, and
	/// [`Style::ink`] must be `Some(...)` (even with `width: 0.0`) for hatching
	/// to draw.
	pub hatch: f32,
}

impl Default for Toon {
	/// Three bands, crisp edges, a cool violet shade, a natural highlight,
	/// and no hatching.
	fn default() -> Self {
		Self {
			bands: 3,
			softness: 0.0,
			shade: [0.42, 0.40, 0.58],
			specular: 1.0,
			hatch: 0.0,
		}
	}
}

/// A scene's ink: the line drawn around its models and, optionally, inside
/// them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ink {
	/// Linear RGB, each from 0 to 1. Lines draw in exactly this colour:
	/// exposure and tonemapping leave it alone.
	pub color: [f32; 3],
	/// The outline's width, in thousandths of the view's height, so a line
	/// looks the same on every screen density and at every distance: 2 is a
	/// firm pen line, 2.4 pixels on a 1200-pixel view. 0 draws no outline.
	pub width: f32,
	/// The strength of an inner line where a surface turns away from the
	/// viewer, from 0 (none) to 1.
	pub facing: f32,
	/// How much heavier the line is where the surface faces away from the
	/// light, from 0 (even) to 2 (three times as heavy in full shade).
	pub shade_weight: f32,
	/// How much the line's width wanders along its length, from 0 (steady)
	/// to 1. The wander is fixed to the surface, so it moves with the model
	/// and never crawls.
	pub wobble: f32,
	/// How many times a second the wobble is drawn afresh, like animation
	/// "on twos", up to 30; 0 holds it still. It moves on only when the scene
	/// draws a frame anyway, and the same scene time draws the same line.
	pub boil: f32,
	/// Picks the wobble's pattern.
	pub seed: u32,
}

impl Default for Ink {
	/// A firm line in deep violet black, with a slight wobble that holds still.
	fn default() -> Self {
		Self {
			color: [0.034, 0.021, 0.050],
			width: 2.0,
			facing: 0.0,
			shade_weight: 0.0,
			wobble: 0.25,
			boil: 0.0,
			seed: 0,
		}
	}
}

/// How a scene is drawn: its shading and its ink.
///
/// [`Style::default`] is physically based shading with no ink, which is how
/// scenes draw until [`Op::SetStyle`] says otherwise.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
	/// How lit surfaces take the light.
	pub shading: Shading,
	/// The ink, or `None` for no lines.
	pub ink: Option<Ink>,
}

impl Style {
	/// A hand-drawn look: [`Toon::default`] shading and an [`Ink::default`]
	/// line.
	pub fn hand_drawn() -> Self {
		Self {
			shading: Shading::Toon(Toon::default()),
			ink: Some(Ink::default()),
		}
	}

	/// A relief-print look: [`Print::default`] shading and an [`Ink::default`]
	/// line.
	pub fn print() -> Self {
		Self {
			shading: Shading::Print(Print::default()),
			ink: Some(Ink::default()),
		}
	}
}

/// A part's line, set with [`Op::SetInk`]. A field left `None` takes what an
/// enclosing part's setting gave it, or else its default.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartInk {
	/// Multiplies the line's width, from 0 to 8: 0 draws no line (and no inner
	/// line or hatching), 1 the scene's width. At weight 1 and above, the
	/// outline keeps at least a 1-pixel floor; weights between 0 and 1 taper
	/// that floor proportionally to 0 so fading a line out vanishes smoothly.
	/// `None` is 1, except on unlit, blended, faded, and additive parts, which
	/// have none unless one is set. Alpha-masked (cutout), blended, faded, and
	/// additive parts never draw the outline itself, only the inner line and
	/// hatching: fade a part's line out with its weight before fading the part.
	pub weight: Option<f32>,
	/// The line's colour, linear RGB, or `None` for the scene's ink colour.
	pub color: Option<[f32; 3]>,
}

/// The directional light, standing in for the sun or a room's key light.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Light {
	/// The direction the light travels, towards the scene. Need not be unit
	/// length. When [`Light::camera_space`] is `true`, this is in camera
	/// space (`+x` right, `+y` up, `-z` forward into the scene).
	pub direction: [f32; 3],
	/// Linear RGB.
	pub color: [f32; 3],
	/// Illuminance; 3 is a bright interior.
	pub intensity: f32,
	/// How strongly the environment map lights the scene; 1 is as baked.
	pub ambient: f32,
	/// The darkness of the soft shadow under each model, from 0 to 1.
	pub shadow: f32,
	/// Whether [`Light::direction`] is given in camera space instead of world
	/// space, transformed per view so the light stays fixed to the camera
	/// without pose lag in AR or stereo views.
	pub camera_space: bool,
}

impl Default for Light {
	fn default() -> Self {
		Self {
			direction: [-0.4, -1.0, -0.6],
			color: [1.0, 0.97, 0.92],
			intensity: 3.0,
			ambient: 1.0,
			shadow: 0.5,
			camera_space: false,
		}
	}
}

/// What the scene draws behind its models. A host drawing for augmented
/// reality or a headset may pass its own background instead.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Backdrop {
	/// Nothing, so the view shows what is behind it.
	#[default]
	Transparent,
	/// A solid colour, linear RGBA.
	Color([f32; 4]),
	/// The device camera, when the host provides one (augmented reality).
	/// Elsewhere it draws as [`Backdrop::Transparent`].
	Camera,
	/// The scene's [`Sky`], once [`Op::SetSky`] has given it one. Until then it
	/// draws as [`Backdrop::Transparent`].
	Sky,
}

/// An outdoor sky and its sun, which light the whole scene.
///
/// The sun here takes the place of [`Light`]'s, and the sky that of the
/// built-in studio: in the light, in the reflections, and in the shadows.
/// Everything is in physical units, so a lamp of so many candelas is as bright
/// beside this sun as a real one. [`Sky::ev100`] then turns them into a picture,
/// and [`Op::SetExposure`] has no effect.
///
/// It lights the scene whether or not it is drawn: [`Backdrop::Sky`] draws it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sky {
	/// Towards the sun, or the moon. Need not be unit length.
	pub toward_sun: [f32; 3],
	/// Half the sun's width in the sky, in radians: 0.00465 for the real one.
	pub sun_radius: f32,
	/// The sun's light on a surface that faces it, in lux, for linear red,
	/// green, and blue.
	pub sun_illuminance: [f32; 3],
	/// The light of the sky without its sun on level, open ground, in lux.
	pub sky_illuminance: f32,
	/// The sky's colour straight up. All its colours are linear, and only how
	/// they compare matters: [`Sky::sky_illuminance`] sets how bright they are.
	/// A channel may be above 1.
	pub zenith: [f32; 3],
	/// The sky's colour along the horizon.
	pub horizon: [f32; 3],
	/// How high the horizon's colour reaches: the sine of the height at which
	/// the sky has turned to [`Sky::zenith`].
	pub zenith_height: f32,
	/// The clouds' colour.
	pub cloud: [f32; 3],
	/// How much the brighter of two colours is held back where they blend, from
	/// 0, for light that simply adds up, to 1, where each counts for its share
	/// of the brightness. Colours above 1 spread over darker ones, and at about
	/// 0.5 the blend looks even again.
	pub blend: f32,
	/// The light the air adds around the sun, on top of the colours above.
	/// Zeroes for none.
	pub glow: [f32; 3],
	/// The colour of the ground below the horizon, from 0 to 1. The sun and the
	/// sky light it, and it lights whatever faces down. It is not drawn.
	pub ground: [f32; 3],
	/// How far one can see through the haze, in metres: there, things have lost
	/// 98% of their contrast with the sky. Infinity for no haze.
	///
	/// It counts from [`Sky::haze_start`]. With a start of 40 and a visibility of
	/// 800, 98% is gone 840 metres away.
	pub visibility: f32,
	/// How far from the viewer the haze begins, in metres. Up to there the air
	/// is clear, and from there on the haze thickens as it otherwise would from
	/// the viewer. 0 is what real air does.
	///
	/// It keeps the colours of what is close by, in a place whose haze is thick
	/// enough to show between the trees behind it.
	pub haze_start: f32,
	/// How much of the sky's light reaches the haze close by, from 0 to 1. In
	/// the open it is 1. Trees, houses, and hills shade the air between them, so
	/// there it is less: about 0.3 in a creek at sunset. It stops counting with
	/// distance, and what is far away always fades into the sky.
	///
	/// Light probes shade the haze as well, by the models they know. This is for
	/// the rest.
	pub haze_light: f32,
	/// The exposure, as a camera's exposure value at ISO 100: about 15 in full
	/// sun, 12 at sunset, and 7 in a lit room. One more is half as bright.
	pub ev100: f32,
}

impl Sky {
	/// What a light in this scene is multiplied by to become a picture's: 1 for
	/// the brightest light its exposure can hold.
	#[must_use]
	pub fn pre_exposure(&self) -> f32 {
		1.0 / (1.2 * self.ev100.exp2())
	}
}

impl Default for Sky {
	/// Noon near the equator, with a third of the sky under cloud.
	fn default() -> Self {
		Self {
			toward_sun: [-0.076, 0.899, 0.432],
			sun_radius: 0.004_65,
			sun_illuminance: [110_400.0, 99_900.0, 84_000.0],
			sky_illuminance: 20_000.0,
			zenith: [0.112, 0.292, 0.552],
			horizon: [0.716, 0.768, 0.731],
			zenith_height: 0.55,
			cloud: [0.888, 0.896, 0.855],
			blend: 0.0,
			glow: [0.0; 3],
			ground: [0.35, 0.3, 0.25],
			visibility: 20_000.0,
			haze_start: 0.0,
			haze_light: 1.0,
			ev100: 15.0,
		}
	}
}

/// Filmic tonemapping operator used by the HDR post-processing pipeline.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum ToneMapper {
	/// Khronos PBR Neutral: preserves base colors up to bright highlights.
	#[default]
	PbrNeutral = 0,
	/// `AgX` (Troy Sobotka / Blender 4): smooth hue-preserving highlight rolloff.
	AgX = 1,
	/// ACES Fitted (Narkowicz / Hill RRT+ODT curve): high-contrast cinematic curve.
	AcesFitted = 2,
	/// Extended Reinhard luma-preserving curve.
	Reinhard = 3,
	/// Blender's `AgX` view with its *Medium High Contrast* look, so that a
	/// scene can be compared with its Blender render. Greys match to within
	/// 1 in 255, and most colours to within 4; the purest blues and reds are
	/// up to 40 away. [`Self::AgX`] is a different curve.
	///
	/// Set the same exposure in both. Blender's is in stops, and
	/// [`Op::SetExposure`] is a multiplier: 2 to the power of the stops.
	AgXMediumHighContrast = 4,
}

/// Dual-Kawase HDR bloom settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BloomConfig {
	/// Whether bloom is enabled.
	pub enabled: bool,
	/// Linear radiance threshold where bloom starts (default `1.0`).
	pub threshold: f32,
	/// Soft knee around `threshold` in `[0, 1]` (default `0.5`).
	pub soft_knee: f32,
	/// Final additive bloom strength (default `0.25`).
	pub intensity: f32,
	/// Number of downsample/upsample pyramid mip levels (`1..=6`, default `5`).
	pub mip_count: u8,
}

impl Default for BloomConfig {
	fn default() -> Self {
		Self {
			enabled: false,
			threshold: 1.0,
			soft_knee: 0.5,
			intensity: 0.25,
			mip_count: 5,
		}
	}
}

/// Log-luminance histogram automatic exposure settings.
///
/// New scenes are better off with [`Adaptation`]: it leaves an exposure that a scene
/// has chosen as it is, works on every GPU, and is right in the first picture after a
/// cut. While [`PostProcessConfig::adaptation`] is set, this does nothing.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AutoExposureConfig {
	/// Whether GPU histogram auto-exposure is active.
	pub enabled: bool,
	/// Minimum log2 exposure value (default `-4.0`).
	pub min_ev: f32,
	/// Maximum log2 exposure value (default `8.0`).
	pub max_ev: f32,
	/// Adaptation speed towards brighter scenes in EV/s (default `3.0`).
	pub adaptation_speed_up: f32,
	/// Adaptation speed towards darker scenes in EV/s (default `1.5`).
	pub adaptation_speed_down: f32,
	/// Middle-gray calibration key value (default `0.18`).
	pub key_value: f32,
}

impl Default for AutoExposureConfig {
	fn default() -> Self {
		Self {
			enabled: false,
			min_ev: -4.0,
			max_ev: 8.0,
			adaptation_speed_up: 3.0,
			adaptation_speed_down: 1.5,
			key_value: 0.18,
		}
	}
}

/// How edges are smoothed, and hair and leaves that a texture cuts out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum AntiAliasing {
	/// From four samples for each pixel, within one frame.
	#[default]
	Samples = 0,
	/// From one sample for each pixel, in another place in every frame. Each
	/// frame is mixed with the ones before it, which follow whatever moves.
	///
	/// It smooths shading, shadows, and cut-out textures too, and works with
	/// water. It needs [`PostProcessConfig::is_active`], one view that fills the
	/// target, and a background that hides all behind it. Other pictures are
	/// drawn with [`Self::Samples`].
	OverTime = 1,
}

/// HDR post-processing pipeline settings (Render Graph on `RenderTier::Modern`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PostProcessConfig {
	/// Render scene lighting into an `Rgba16Float` HDR target and run the
	/// post-processing graph before presenting.
	pub hdr: bool,
	/// Filmic tonemapping curve applied in the composite pass.
	pub tonemap: ToneMapper,
	/// Dual-Kawase bloom pyramid.
	pub bloom: BloomConfig,
	/// GPU log-luminance histogram auto-exposure.
	pub auto_exposure: AutoExposureConfig,
	/// How edges are smoothed.
	pub anti_aliasing: AntiAliasing,
	/// Lifts shade and holds back bright parts, if set.
	pub local_exposure: Option<LocalExposure>,
	/// Shades what is close together, if set.
	pub contact_shadows: Option<ContactShadows>,
	/// Has the exposure follow the light, if set. It works without any of the
	/// others and on every GPU, and takes the place of
	/// [`auto_exposure`](Self::auto_exposure).
	pub adaptation: Option<Adaptation>,
}

impl PostProcessConfig {
	/// Returns `true` when any HDR post-processing stage is requested.
	#[must_use]
	pub const fn is_active(&self) -> bool {
		self.hdr
			|| self.bloom.enabled
			|| self.auto_exposure.enabled
			|| self.local_exposure.is_some()
			|| !matches!(self.tonemap, ToneMapper::PbrNeutral)
	}
}

/// Kind of punctual light evaluated in the 3D Clustered Forward+ grid.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PunctualLightKind {
	/// Omnidirectional point light with inverse-square Frostbite windowing.
	Point,
	/// Conical spotlight pointing along [`PunctualLight::direction`].
	Spot {
		/// Inner full-intensity half-angle in radians.
		inner_cone: f32,
		/// Outer cutoff half-angle in radians.
		outer_cone: f32,
	},
	/// Rectangular area light oriented along [`PunctualLight::direction`]
	/// (evaluated via representative-point / horizon-clipped specular + diffuse).
	AreaRect {
		/// Rectangle width in metres.
		width: f32,
		/// Rectangle height in metres.
		height: f32,
	},
}

/// A dynamic punctual light source culled per 3D frustum cluster on the GPU.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PunctualLight {
	/// Light emitter geometry (`Point`, `Spot`, or `AreaRect`).
	pub kind: PunctualLightKind,
	/// World-space position in metres.
	pub position: [f32; 3],
	/// World-space forward direction (used by `Spot` and `AreaRect`).
	pub direction: [f32; 3],
	/// Linear RGB emission color.
	pub color: [f32; 3],
	/// Luminous intensity (candelas / physical units).
	pub intensity: f32,
	/// Smooth attenuation cutoff radius in metres.
	pub range: f32,
	/// Whether this light renders into the local shadow atlas (up to 16 casters).
	pub casts_shadow: bool,
}

impl PunctualLight {
	/// Creates a point light at `position` with linear `color`, `intensity`, and `range`.
	#[must_use]
	pub const fn point(position: [f32; 3], color: [f32; 3], intensity: f32, range: f32) -> Self {
		Self {
			kind: PunctualLightKind::Point,
			position,
			direction: [0.0, -1.0, 0.0],
			color,
			intensity,
			range,
			casts_shadow: false,
		}
	}

	/// Creates a spotlight at `position` pointing along `direction`.
	#[must_use]
	pub const fn spot(
		position: [f32; 3],
		direction: [f32; 3],
		color: [f32; 3],
		intensity: f32,
		range: f32,
		inner_cone: f32,
		outer_cone: f32,
	) -> Self {
		Self {
			kind: PunctualLightKind::Spot {
				inner_cone,
				outer_cone,
			},
			position,
			direction,
			color,
			intensity,
			range,
			casts_shadow: false,
		}
	}

	/// Creates a rectangular area light at `position` facing `direction`.
	#[must_use]
	pub const fn area_rect(
		position: [f32; 3],
		direction: [f32; 3],
		color: [f32; 3],
		intensity: f32,
		range: f32,
		width: f32,
		height: f32,
	) -> Self {
		Self {
			kind: PunctualLightKind::AreaRect { width, height },
			position,
			direction,
			color,
			intensity,
			range,
			casts_shadow: false,
		}
	}

	/// Enables or disables local shadow-atlas casting for this light.
	#[must_use]
	pub const fn with_shadow(mut self, casts_shadow: bool) -> Self {
		self.casts_shadow = casts_shadow;
		self
	}
}

/// Real-time Cascaded Shadow Maps (CSM) + local shadow atlas configuration.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ShadowConfig {
	/// Enables real directional Cascaded Shadow Maps and local spot shadows.
	/// In a scene that is already on screen they appear once their shaders are
	/// compiled, which can take a second the first time an app runs.
	pub enabled: bool,
	/// Number of directional cascades (`1..=4`, default `4`).
	pub cascades: u8,
	/// Shadow map resolution per cascade in texels (`256..=4096`, default
	/// `1024`), rounded up to a multiple of 256.
	pub resolution: u32,
	/// Maximum view distance covered by directional cascades in metres (default `60.0`).
	pub max_distance: f32,
	/// How the distance is shared out between the cascades: evenly at `0.0`, by
	/// equal ratios at `1.0`, and between the two otherwise (default `0.75`). The
	/// higher it is, the nearer the first cascades end and the finer their maps
	/// are. [`Self::with_first_map_to`] sets it by a distance.
	pub split_lambda: f32,
	/// More offset toward the sun, in metres (default `0.0`). The renderer
	/// already keeps surfaces from shading themselves, by the size of each
	/// map's own texels, so few scenes need this.
	pub depth_bias: f32,
	/// More offset along the surface's normal, in metres (default `0.0`), on
	/// the same terms.
	pub normal_bias: f32,
	/// How soft the edges of spot lights' shadows are, as a radius in texels of
	/// their maps, and of the sun's where `sun_width` is zero (default `1.5`).
	pub pcf_radius: f32,
	/// How wide the sun looks, in degrees (default `0.53`, as seen from Earth).
	/// It makes shadows sharp where they touch what casts them and softer with
	/// distance, by the true width in metres. `0.0` makes every edge as soft as
	/// `pcf_radius` says instead. A scene with a [`Sky`] uses the sky's
	/// [`Sky::sun_radius`] and not this.
	pub sun_width: f32,
}

impl Default for ShadowConfig {
	fn default() -> Self {
		Self {
			enabled: false,
			cascades: 4,
			resolution: 1024,
			max_distance: 60.0,
			split_lambda: 0.75,
			depth_bias: 0.0,
			normal_bias: 0.0,
			pcf_radius: 1.5,
			sun_width: 0.53,
		}
	}
}

impl ShadowConfig {
	/// Sets [`Self::split_lambda`] so that the first and finest map reaches
	/// `distance` metres ahead of a camera whose near plane is at `near`.
	///
	/// A narrow lens does not make that map any finer: how far it reaches does.
	/// For a close-up, let it end a little behind the face. What is further off is
	/// in coarser maps then, so give it back when the shot is over. Set it once for
	/// a shot, not in every frame, since edges change a little with it.
	///
	/// Set `cascades` and `max_distance` first. A distance that no `split_lambda`
	/// gives becomes the nearest one that does, and a single map always reaches
	/// `max_distance`.
	#[must_use]
	pub fn with_first_map_to(mut self, distance: f32, near: f32) -> Self {
		if self.cascades > 1 {
			let share = 1.0 / f32::from(self.cascades);
			let [even, by_ratio] = Self::splits(near, self.max_distance, share);
			self.split_lambda = ((even - distance) / (even - by_ratio)).clamp(0.0, 1.0);
		}

		self
	}

	/// How far ahead a `share` of the cascades reaches, shared out evenly and by
	/// equal ratios.
	pub(crate) fn splits(near: f32, max_distance: f32, share: f32) -> [f32; 2] {
		[
			near + (max_distance - near) * share,
			near * (max_distance / near).powf(share),
		]
	}
}

/// Live L2 spherical-harmonic irradiance probe (e.g. from ARKit
/// `AREnvironmentProbeAnchor` or ARCore `EnvironmentalHdr`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EnvironmentProbe {
	/// Nine pre-scaled RGB spherical-harmonic irradiance coefficients (bands 0..=2).
	/// In a scene with a [`Sky`], they are in candelas a square metre.
	pub sh: [[f32; 3]; 9],
	/// Overall intensity multiplier (default `1.0`).
	pub intensity: f32,
}

impl Default for EnvironmentProbe {
	fn default() -> Self {
		Self {
			sh: [[0.0; 3]; 9],
			intensity: 1.0,
		}
	}
}

/// A change to a scene.
#[derive(Clone, Debug, PartialEq)]
pub enum Op {
	/// Loads a model file from the app's assets, by a relative path such as
	/// `models/reaper.glb`. [`Event::AssetLoaded`] or [`Event::AssetFailed`]
	/// follows. Loading the same path twice shares one copy.
	LoadAsset {
		/// The id the guest gives the asset.
		asset: AssetId,
		/// A relative path inside the app's assets, with `/` separators.
		path: String,
	},
	/// Forgets an asset. Instances already spawned from it keep drawing.
	UnloadAsset {
		/// The asset to forget.
		asset: AssetId,
	},
	/// Adds a node: an instance of `asset`, or an empty group when `asset` is
	/// `None`. An instance of an asset that is still loading appears when it
	/// loads; ops sent to it meanwhile apply then.
	Spawn {
		/// The id the guest gives the node.
		node: NodeId,
		/// The model to instance.
		asset: Option<AssetId>,
		/// The node it moves with, or `None` for the scene's root. A model
		/// spawned under another model is a figure of its own: in
		/// [`Shading::Print`] it keeps its own paper knockout. To print it as
		/// one figure with its parent, [`Op::Attach`] it instead.
		parent: Option<NodeId>,
	},
	/// Removes a node and every node under it.
	Remove {
		/// The node to remove.
		node: NodeId,
	},
	/// Places a node relative to its parent.
	SetTransform {
		/// The node to move.
		node: NodeId,
		/// Its new transform.
		transform: Transform,
	},
	/// Moves a node from where it is to `transform` over `seconds`, along
	/// `easing`: translation and scale along a straight line, rotation along
	/// the shorter arc. The scene draws every frame of the way. Another ease
	/// on the node starts from wherever this one has got to, and a
	/// [`Op::SetTransform`] stops it where it is set.
	EaseTransform {
		/// The node to move.
		node: NodeId,
		/// Where it ends up, relative to its parent.
		transform: Transform,
		/// How long the way takes; zero puts it there at once.
		seconds: f32,
		/// How it moves along the way.
		easing: Easing,
	},
	/// Shows or hides a node and everything under it.
	SetVisible {
		/// The node.
		node: NodeId,
		/// Whether it draws.
		visible: bool,
	},
	/// Shows or hides a named part inside a model instance, such as one of
	/// several heads, and everything under it.
	SetPartVisible {
		/// The model instance.
		node: NodeId,
		/// The part's node name in the model file.
		part: String,
		/// Whether it draws.
		visible: bool,
	},
	/// Starts an animation clip.
	Play {
		/// The model instance.
		node: NodeId,
		/// The clip and how to play it.
		play: Play,
	},
	/// Stops the clip playing, fading back to the rest pose over `fade`
	/// seconds.
	Stop {
		/// The model instance.
		node: NodeId,
		/// Seconds to fade out; zero cuts.
		fade: f32,
	},
	/// Sets a morph target's weight. It replaces whatever a playing clip sets
	/// for that target, until the guest sets it again.
	SetMorphWeight {
		/// The model instance.
		node: NodeId,
		/// The part whose mesh has the target, or `None` for every mesh in the
		/// instance with a target of that name.
		part: Option<String>,
		/// The target's name, from the mesh's `extras.targetNames`.
		target: String,
		/// Usually between 0 and 1.
		weight: f32,
	},
	/// Moves a named part of a model instance (a bone, a pivot, any node)
	/// from where its rest pose or the playing clip puts it, such as a head
	/// turned towards something or a leg swung by the game.
	///
	/// `offset` is applied in the part's own frame, after the pose: it turns
	/// the part about its own origin and moves it along its own axes, and
	/// everything under the part follows. It replaces the part's last
	/// offset, and [`Transform::IDENTITY`] releases it. Over `seconds` the
	/// part moves there in a straight line from where it is now, on the
	/// host's own clock, so a guest that sends one offset per tick with the
	/// tick's length is drawn smoothly between ticks. Zero jumps there.
	SetPartOffset {
		/// The model instance.
		node: NodeId,
		/// The part's node name in the model file.
		part: String,
		/// The move, in the part's own frame.
		offset: Transform,
		/// Seconds to get there; zero jumps.
		seconds: f32,
	},
	/// Changes how a model instance's materials draw.
	SetMaterial {
		/// The model instance.
		node: NodeId,
		/// The part to change, with everything under it, or `None` for the
		/// whole instance.
		part: Option<String>,
		/// What to change.
		material: MaterialOverride,
	},
	/// Sets how a model instance's parts meet what is behind them.
	SetBlend {
		/// The model instance.
		node: NodeId,
		/// The part to change, with everything under it, or `None` for the
		/// whole instance.
		part: Option<String>,
		/// How it blends.
		blend: Blend,
	},
	/// Wets a model instance's parts, from dry at 0 to soaked at 1. Water
	/// darkens what soaks it up and gives it a smooth, shining skin, so it
	/// shows most on what was rough: earth, wood, cloth. Metal only shines
	/// more. Ground keeps what its own mask says of water where that is more.
	SetWetness {
		/// The model instance.
		node: NodeId,
		/// The part to change, with everything under it, or `None` for the
		/// whole instance. A later setting wins where parts overlap.
		part: Option<String>,
		/// How wet it is, from 0 to 1.
		wetness: f32,
	},
	/// Sets how the scene is drawn: its shading and its ink line.
	SetStyle(Style),
	/// Sets the line on a model instance's parts: its weight and colour.
	/// It replaces the line set before for the same part, and a later setting
	/// wins where parts overlap, field by field: a field left `None` keeps
	/// what a setting on an enclosing part gave it, so
	/// [`PartInk::default`] returns a part to what encloses it.
	SetInk {
		/// The model instance.
		node: NodeId,
		/// The part to change, with everything under it, or `None` for the
		/// whole instance.
		part: Option<String>,
		/// The line.
		ink: PartInk,
	},
	/// Sets relief-print overrides for a model instance, a named part and its
	/// subtree, or primitives with a glTF material name or base name (see
	/// [`PrintTarget::Material`]). Replaces any earlier override for the same
	/// `target`, so [`PrintOverride::default`] clears that target back to
	/// inheriting from broader targets.
	SetPrint {
		/// The model instance.
		node: NodeId,
		/// Which primitives to override.
		target: PrintTarget,
		/// The print overrides.
		print: PrintOverride,
	},
	/// Turns a model instance's shadow on or off: the soft one under it, and the
	/// one it casts into shadow maps. Instances cast one by default. A model the
	/// ground is made of can leave its own out and still be shaded by others.
	SetShadow {
		/// The model instance.
		node: NodeId,
		/// Whether it casts a shadow.
		cast: bool,
	},
	/// Makes `node` move with a named part (a bone, a socket, any node) of
	/// the instance `target`, such as a weapon in a hand. An empty `bone`
	/// attaches it to the instance itself. An attached model prints as one
	/// figure with `target`: in [`Shading::Print`] they share one paper
	/// knockout, with no paper between them.
	Attach {
		/// The node to attach.
		node: NodeId,
		/// The model instance to attach it to.
		target: NodeId,
		/// The part's node name in `target`'s model file.
		bone: String,
	},
	/// Places a perspective camera in the scene.
	SetCamera {
		/// The camera's place; it looks along its own -z with +y up.
		transform: Transform,
		/// The vertical field of view, in radians.
		fov_y: f32,
		/// The nearest distance drawn, in metres.
		near: f32,
		/// The farthest distance drawn, in metres.
		far: f32,
	},
	/// Uses explicit view and projection matrices, column-major, such as the
	/// ones an augmented-reality session reports. A host rendering for a
	/// headset passes its own per eye instead.
	SetCameraMatrices {
		/// World to view.
		view: [f32; 16],
		/// View to clip space, with depth from 0 to 1.
		projection: [f32; 16],
	},
	/// Sets the directional light and the environment's strength.
	SetLight(Light),
	/// Sets what draws behind the models.
	SetBackdrop(Backdrop),
	/// Sets the exposure: 1 is neutral, 2 one stop brighter.
	SetExposure(f32),
	/// Casts a ray through the scene. [`Event::RaycastHits`] answers with
	/// `request`.
	Raycast {
		/// Echoed in the answer.
		request: RequestId,
		/// Where the ray starts, in world space.
		origin: [f32; 3],
		/// Where it points; need not be unit length.
		direction: [f32; 3],
		/// How far it reaches, in metres.
		max_distance: f32,
	},
	/// Casts a ray from the camera through a point of the view: `x` and `y`
	/// from 0 to 1, from the top-left corner. [`Event::RaycastHits`] answers
	/// with `request`.
	RaycastScreen {
		/// Echoed in the answer.
		request: RequestId,
		/// From 0 (left) to 1 (right).
		x: f32,
		/// From 0 (top) to 1 (bottom).
		y: f32,
	},
	/// Configures HDR rendering, filmic tonemapping, Dual-Kawase bloom, and
	/// histogram auto-exposure (`RenderTier::Modern`).
	SetPostProcess(PostProcessConfig),
	/// Replaces the scene's dynamic punctual lights (`Point`, `Spot`, `AreaRect`),
	/// culled on the GPU via 3D Clustered Forward+ (up to [`MAX_PUNCTUAL_LIGHTS`](crate::MAX_PUNCTUAL_LIGHTS)).
	SetPunctualLights(Vec<PunctualLight>),
	/// Configures real-time directional Cascaded Shadow Maps (CSM) and local
	/// spot-light shadow atlas rendering.
	SetShadows(ShadowConfig),
	/// Updates the scene's live spherical-harmonic environment probe (e.g. from
	/// ARKit/ARCore light estimation); `None` returns to the active sky/IBL map.
	SetEnvironmentProbe(Option<EnvironmentProbe>),
	/// Lights the scene with an outdoor sky; `None` returns to [`Light`] and the
	/// active environment map. A probe set with [`Op::SetEnvironmentProbe`]
	/// still decides the shade's light.
	SetSky(Option<Sky>),
}

/// One place a ray met a model.
#[derive(Clone, Debug, PartialEq)]
pub struct Hit {
	/// The model instance that was hit.
	pub node: NodeId,
	/// The name of the part that was hit, from the model file.
	pub part: String,
	/// Metres from the ray's origin.
	pub distance: f32,
	/// Where, in world space.
	pub point: [f32; 3],
	/// The surface's unit normal there, in world space.
	pub normal: [f32; 3],
}

/// Something the host tells the guest about its scene.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
	/// An asset loaded; instances of it now draw.
	AssetLoaded {
		/// The asset.
		asset: AssetId,
		/// Its animation clips' names.
		clips: Vec<String>,
	},
	/// An asset could not load.
	AssetFailed {
		/// The asset.
		asset: AssetId,
		/// Why, in English.
		message: String,
	},
	/// A clip played with [`LoopMode::Once`] reached its end.
	AnimationFinished {
		/// The model instance.
		node: NodeId,
		/// The clip.
		clip: String,
	},
	/// What a raycast met, nearest first.
	RaycastHits {
		/// The raycast's request.
		request: RequestId,
		/// The hits, nearest first; empty when it met nothing.
		hits: Vec<Hit>,
	},
}

/// Why a batch could not be decoded.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodeError(pub &'static str);

impl fmt::Display for DecodeError {
	fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
		write!(formatter, "invalid scene batch: {}", self.0)
	}
}

impl std::error::Error for DecodeError {}

// Op tags. Never reuse a retired number.
const LOAD_ASSET: u8 = 1;
const UNLOAD_ASSET: u8 = 2;
const SPAWN: u8 = 3;
const REMOVE: u8 = 4;
const SET_TRANSFORM: u8 = 5;
const SET_VISIBLE: u8 = 6;
const SET_PART_VISIBLE: u8 = 7;
const PLAY: u8 = 8;

const STOP: u8 = 9;
const SET_MORPH_WEIGHT: u8 = 10;
const SET_MATERIAL: u8 = 11;
const SET_SHADOW: u8 = 12;
const ATTACH: u8 = 13;
const SET_CAMERA: u8 = 14;
const SET_CAMERA_MATRICES: u8 = 15;
const SET_LIGHT: u8 = 16;

const SET_BACKDROP: u8 = 17;
const SET_EXPOSURE: u8 = 18;
const RAYCAST: u8 = 19;
const RAYCAST_SCREEN: u8 = 20;
const SET_PART_OFFSET: u8 = 21;
const SET_BLEND: u8 = 22;
const SET_STYLE: u8 = 23;
const SET_INK: u8 = 24;

const EASE_TRANSFORM: u8 = 25;
/// A [`Play`] that eases its crossfade or starts at a phase; one that does
/// neither is written as [`PLAY`], as it always was.
const PLAY_EASED: u8 = 26;
/// A [`Style`] whose shading is [`Shading::Print`]; PBR and Toon styles stay
/// on [`SET_STYLE`].
const SET_STYLE_PRINT: u8 = 27;
const SET_PRINT: u8 = 28;
/// A [`Light`] whose direction is in camera space; world-space lights stay
/// on [`SET_LIGHT`].
const SET_LIGHT_CAMERA: u8 = 29;
const SET_POST_PROCESS: u8 = 30;
const SET_PUNCTUAL_LIGHTS: u8 = 31;
const SET_SHADOWS: u8 = 32;
const SET_ENVIRONMENT_PROBE: u8 = 33;
const SET_SKY: u8 = 34;
const SET_WETNESS: u8 = 35;

// Event tags.
const ASSET_LOADED: u8 = 1;
const ASSET_FAILED: u8 = 2;
const ANIMATION_FINISHED: u8 = 3;
const RAYCAST_HITS: u8 = 4;

struct Writer(Vec<u8>);

impl Writer {
	fn u8(&mut self, value: u8) {
		self.0.push(value);
	}

	fn u16(&mut self, value: u16) {
		self.0.extend_from_slice(&value.to_le_bytes());
	}

	fn u32(&mut self, value: u32) {
		self.0.extend_from_slice(&value.to_le_bytes());
	}

	fn f32(&mut self, value: f32) {
		self.0.extend_from_slice(&value.to_le_bytes());
	}

	fn floats(&mut self, values: &[f32]) {
		for value in values {
			self.f32(*value);
		}
	}

	fn bool(&mut self, value: bool) {
		self.u8(u8::from(value));
	}

	/// A string, cut at a character boundary to what a u16 length holds.
	fn str(&mut self, value: &str) {
		let mut end = value.len().min(usize::from(u16::MAX));

		while !value.is_char_boundary(end) {
			end -= 1;
		}

		self.u16(end as u16);
		self.0.extend_from_slice(&value.as_bytes()[..end]);
	}

	fn option<T>(&mut self, value: Option<T>, write: impl FnOnce(&mut Self, T)) {
		match value {
			Some(value) => {
				self.u8(1);
				write(self, value);
			}
			None => self.u8(0),
		}
	}

	fn transform(&mut self, transform: &Transform) {
		self.floats(&transform.translation);
		self.floats(&transform.rotation);
		self.floats(&transform.scale);
	}
}

struct Reader<'a> {
	bytes: &'a [u8],
}

impl<'a> Reader<'a> {
	fn take(&mut self, count: usize) -> Result<&'a [u8], DecodeError> {
		if self.bytes.len() < count {
			return Err(DecodeError("it ends early"));
		}

		let (taken, rest) = self.bytes.split_at(count);
		self.bytes = rest;
		Ok(taken)
	}

	fn array<const N: usize>(&mut self) -> Result<[u8; N], DecodeError> {
		let mut array = [0; N];
		array.copy_from_slice(self.take(N)?);
		Ok(array)
	}

	fn u8(&mut self) -> Result<u8, DecodeError> {
		Ok(self.array::<1>()?[0])
	}

	fn u16(&mut self) -> Result<u16, DecodeError> {
		Ok(u16::from_le_bytes(self.array()?))
	}

	fn u32(&mut self) -> Result<u32, DecodeError> {
		Ok(u32::from_le_bytes(self.array()?))
	}

	fn f32(&mut self) -> Result<f32, DecodeError> {
		Ok(f32::from_le_bytes(self.array()?))
	}

	fn floats<const N: usize>(&mut self) -> Result<[f32; N], DecodeError> {
		let mut values = [0.0; N];

		for value in &mut values {
			*value = self.f32()?;
		}

		Ok(values)
	}

	fn bool(&mut self) -> Result<bool, DecodeError> {
		match self.u8()? {
			0 => Ok(false),
			1 => Ok(true),
			_ => Err(DecodeError("a flag is neither 0 nor 1")),
		}
	}

	fn str(&mut self, limit: usize) -> Result<String, DecodeError> {
		let length = usize::from(self.u16()?);

		if length > limit {
			return Err(DecodeError("a string is longer than its limit"));
		}

		std::str::from_utf8(self.take(length)?)
			.map(str::to_owned)
			.map_err(|_| DecodeError("a string is not UTF-8"))
	}

	fn option<T>(
		&mut self,
		read: impl FnOnce(&mut Self) -> Result<T, DecodeError>,
	) -> Result<Option<T>, DecodeError> {
		if self.bool()? {
			read(self).map(Some)
		} else {
			Ok(None)
		}
	}

	fn transform(&mut self) -> Result<Transform, DecodeError> {
		Ok(Transform {
			translation: self.floats()?,
			rotation: self.floats()?,
			scale: self.floats()?,
		})
	}

	fn header(&mut self, magic: [u8; 4]) -> Result<usize, DecodeError> {
		if self.take(4)? != magic {
			return Err(DecodeError("it does not start with the expected magic"));
		}

		if self.u8()? != VERSION {
			return Err(DecodeError("its version is not supported"));
		}

		let count = self.u32()? as usize;

		if count > crate::MAX_OPS {
			return Err(DecodeError("it holds more entries than the limit"));
		}

		Ok(count)
	}
}

fn write_material(writer: &mut Writer, material: &MaterialOverride) {
	writer.option(material.color, |writer, color| writer.floats(&color));
	writer.option(material.emissive, |writer, color| writer.floats(&color));
	writer.option(material.emissive_strength, Writer::f32);
	writer.option(material.opacity, Writer::f32);
	writer.option(material.rim, |writer, rim| {
		writer.floats(&rim.color);
		writer.f32(rim.strength);
		writer.f32(rim.power);
	});
}

fn read_material(reader: &mut Reader<'_>) -> Result<MaterialOverride, DecodeError> {
	Ok(MaterialOverride {
		color: reader.option(Reader::floats)?,
		emissive: reader.option(Reader::floats)?,
		emissive_strength: reader.option(Reader::f32)?,
		opacity: reader.option(Reader::f32)?,
		rim: reader.option(|reader| {
			Ok(Rim {
				color: reader.floats()?,
				strength: reader.f32()?,
				power: reader.f32()?,
			})
		})?,
	})
}

fn write_ink(writer: &mut Writer, ink: Option<Ink>) {
	writer.option(ink, |writer, ink| {
		writer.floats(&ink.color);
		writer.floats(&[
			ink.width,
			ink.facing,
			ink.shade_weight,
			ink.wobble,
			ink.boil,
		]);
		writer.u32(ink.seed);
	});
}

fn read_ink(reader: &mut Reader<'_>) -> Result<Option<Ink>, DecodeError> {
	reader.option(|reader| {
		let color = reader.floats()?;
		let [width, facing, shade_weight, wobble, boil] = reader.floats()?;
		Ok(Ink {
			color,
			width,
			facing,
			shade_weight,
			wobble,
			boil,
			seed: reader.u32()?,
		})
	})
}

/// `shading:u8 (0 Pbr | 1 Toon bands:u8 softness:f32 shade:f32×3
/// specular:f32 hatch:f32) ink:opt<color:f32×3 width:f32 facing:f32
/// shade_weight:f32 wobble:f32 boil:f32 seed:u32>`
fn write_style(writer: &mut Writer, style: &Style) {
	match style.shading {
		Shading::Pbr => writer.u8(0),
		Shading::Toon(toon) => {
			writer.u8(1);
			writer.u8(toon.bands);
			writer.f32(toon.softness);
			writer.floats(&toon.shade);
			writer.floats(&[toon.specular, toon.hatch]);
		}
		Shading::Print(_) => unreachable!("print styles encode with SET_STYLE_PRINT"),
	}

	write_ink(writer, style.ink);
}

fn read_style(reader: &mut Reader<'_>) -> Result<Style, DecodeError> {
	let shading = match reader.u8()? {
		0 => Shading::Pbr,
		1 => {
			let bands = reader.u8()?;
			let softness = reader.f32()?;
			let shade = reader.floats()?;
			let [specular, hatch] = reader.floats()?;
			Shading::Toon(Toon {
				bands,
				softness,
				shade,
				specular,
				hatch,
			})
		}
		_ => return Err(DecodeError("an unknown shading")),
	};

	let ink = read_ink(reader)?;
	Ok(Style { shading, ink })
}

fn write_style_print(writer: &mut Writer, print: &Print, ink: Option<Ink>) {
	writer.floats(&[print.t_lit, print.t_deep, print.t_cross, print.rim]);
	writer.floats(&print.paper);
	writer.floats(&[
		print.knockout_width,
		print.hatch_per_m,
		print.hatch_gain,
		print.hatch_max,
		print.cross_duty,
	]);
	writer.floats(&print.fade_px);
	writer.floats(&[
		print.side_heavy,
		print.side_drop,
		print.side_from,
		print.side_to,
		print.wobble_frequency,
	]);
	write_ink(writer, ink);
}

fn read_style_print(reader: &mut Reader<'_>) -> Result<Style, DecodeError> {
	let [t_lit, t_deep, t_cross, rim] = reader.floats()?;
	let paper = reader.floats()?;
	let [
		knockout_width,
		hatch_per_m,
		hatch_gain,
		hatch_max,
		cross_duty,
	] = reader.floats()?;
	let fade_px = reader.floats()?;
	let [side_heavy, side_drop, side_from, side_to, wobble_frequency] = reader.floats()?;
	let ink = read_ink(reader)?;
	Ok(Style {
		shading: Shading::Print(Print {
			t_lit,
			t_deep,
			t_cross,
			rim,
			paper,
			knockout_width,
			hatch_per_m,
			hatch_gain,
			hatch_max,
			cross_duty,
			fade_px,
			side_heavy,
			side_drop,
			side_from,
			side_to,
			wobble_frequency,
		}),
		ink,
	})
}

fn write_print_override(writer: &mut Writer, print: &PrintOverride) {
	writer.option(print.lit, |writer, color| writer.floats(&color));
	writer.option(print.shade, |writer, color| writer.floats(&color));
	writer.option(print.deep, |writer, color| writer.floats(&color));
	writer.option(print.spot, |writer, color| writer.floats(&color));
	writer.option(print.mode, |writer, mode| {
		writer.u8(match mode {
			PrintMode::Banded => 0,
			PrintMode::Flat => 1,
		});
	});
	writer.option(print.hatch_min, Writer::f32);
	writer.option(print.hatch_per_m, Writer::f32);
	writer.option(print.cross_hatch, Writer::bool);

	writer.option(print.specular, Writer::f32);
	writer.option(print.rim, Writer::bool);
	writer.option(print.ink_weight, Writer::f32);
	writer.option(print.knockout, Writer::bool);
	writer.option(print.boil_step, Writer::u8);
}

fn read_print_override(reader: &mut Reader<'_>) -> Result<PrintOverride, DecodeError> {
	Ok(PrintOverride {
		lit: reader.option(Reader::floats)?,
		shade: reader.option(Reader::floats)?,
		deep: reader.option(Reader::floats)?,
		spot: reader.option(Reader::floats)?,
		mode: reader.option(|reader| match reader.u8()? {
			0 => Ok(PrintMode::Banded),
			1 => Ok(PrintMode::Flat),
			_ => Err(DecodeError("an unknown print mode")),
		})?,

		hatch_min: reader.option(Reader::f32)?,
		hatch_per_m: reader.option(Reader::f32)?,
		cross_hatch: reader.option(Reader::bool)?,
		specular: reader.option(Reader::f32)?,
		rim: reader.option(Reader::bool)?,
		ink_weight: reader.option(Reader::f32)?,
		knockout: reader.option(Reader::bool)?,
		boil_step: reader.option(Reader::u8)?,
	})
}

fn write_adaptation(writer: &mut Writer, adaptation: Adaptation) {
	writer.floats(&adaptation.band);
	writer.floats(&adaptation.limits);
	writer.floats(&[
		adaptation.follow,
		adaptation.opening,
		adaptation.closing,
		adaptation.point_share,
	]);
	writer.option(adaptation.point, |writer, point| writer.floats(&point));
}

fn read_adaptation(reader: &mut Reader<'_>) -> Result<Adaptation, DecodeError> {
	let band = reader.floats()?;
	let limits = reader.floats()?;
	let [follow, opening, closing, point_share] = reader.floats()?;

	Ok(Adaptation {
		band,
		follow,
		limits,
		opening,
		closing,
		point: reader.option(Reader::floats)?,
		point_share,
	})
}

fn write_local_exposure(writer: &mut Writer, exposure: LocalExposure) {
	let points = exposure.lift.points();
	writer.u8(points.len() as u8);

	for point in points {
		writer.floats(point);
	}

	writer.floats(&exposure.limits);
	writer.floats(&[exposure.detail, exposure.radius, exposure.edge]);
}

fn read_local_exposure(reader: &mut Reader<'_>) -> Result<LocalExposure, DecodeError> {
	let count = usize::from(reader.u8()?);
	let mut points = [[0.0; 2]; MAX_LIFT_POINTS];
	let points = points
		.get_mut(..count)
		.ok_or(DecodeError("too many points in a curve"))?;

	for point in &mut *points {
		*point = reader.floats()?;
	}

	let lift = LiftCurve::new(points);
	let limits = reader.floats()?;
	let [detail, radius, edge] = reader.floats()?;

	Ok(LocalExposure {
		lift,
		limits,
		detail,
		radius,
		edge,
	})
}

fn read_easing(reader: &mut Reader<'_>) -> Result<Easing, DecodeError> {
	Ok(match reader.u8()? {
		0 => Easing::Linear,
		1 => Easing::Smooth,
		2 => Easing::In,
		3 => Easing::Out,
		_ => return Err(DecodeError("an unknown easing")),
	})
}

/// `clip:str speed:f32 mode:u8 fade:f32`, then for [`PLAY_EASED`]
/// `fade_easing:u8 phase:opt<f32>`.
fn read_play(reader: &mut Reader<'_>, eased: bool) -> Result<Play, DecodeError> {
	let mut play = Play {
		clip: reader.str(crate::MAX_NAME_BYTES)?,
		speed: reader.f32()?,

		mode: match reader.u8()? {
			0 => LoopMode::Once,
			1 => LoopMode::Loop,
			2 => LoopMode::PingPong,
			_ => return Err(DecodeError("an unknown loop mode")),
		},

		fade: reader.f32()?,
		fade_easing: Easing::Linear,
		phase: None,
	};

	if eased {
		play.fade_easing = read_easing(reader)?;
		play.phase = reader.option(Reader::f32)?;
	}

	Ok(play)
}

impl Op {
	#[allow(clippy::too_many_lines)]
	fn write(&self, writer: &mut Writer) {
		match self {
			Self::LoadAsset { asset, path } => {
				writer.u8(LOAD_ASSET);
				writer.u32(asset.0);
				writer.str(path);
			}
			Self::UnloadAsset { asset } => {
				writer.u8(UNLOAD_ASSET);
				writer.u32(asset.0);
			}
			Self::Spawn {
				node,
				asset,
				parent,
			} => {
				writer.u8(SPAWN);
				writer.u32(node.0);
				writer.option(*asset, |writer, asset| writer.u32(asset.0));
				writer.option(*parent, |writer, parent| writer.u32(parent.0));
			}
			Self::Remove { node } => {
				writer.u8(REMOVE);
				writer.u32(node.0);
			}
			Self::SetTransform { node, transform } => {
				writer.u8(SET_TRANSFORM);
				writer.u32(node.0);
				writer.transform(transform);
			}
			Self::EaseTransform {
				node,
				transform,
				seconds,
				easing,
			} => {
				writer.u8(EASE_TRANSFORM);
				writer.u32(node.0);
				writer.transform(transform);
				writer.f32(*seconds);
				writer.u8(*easing as u8);
			}
			Self::SetVisible { node, visible } => {
				writer.u8(SET_VISIBLE);
				writer.u32(node.0);
				writer.bool(*visible);
			}
			Self::SetPartVisible {
				node,
				part,
				visible,
			} => {
				writer.u8(SET_PART_VISIBLE);
				writer.u32(node.0);
				writer.str(part);
				writer.bool(*visible);
			}
			Self::Play { node, play } => {
				let eased = play.fade_easing != Easing::Linear || play.phase.is_some();
				writer.u8(if eased { PLAY_EASED } else { PLAY });
				writer.u32(node.0);
				writer.str(&play.clip);
				writer.f32(play.speed);
				writer.u8(play.mode as u8);
				writer.f32(play.fade);

				if eased {
					writer.u8(play.fade_easing as u8);
					writer.option(play.phase, Writer::f32);
				}
			}
			Self::Stop { node, fade } => {
				writer.u8(STOP);
				writer.u32(node.0);
				writer.f32(*fade);
			}
			Self::SetMorphWeight {
				node,
				part,
				target,
				weight,
			} => {
				writer.u8(SET_MORPH_WEIGHT);
				writer.u32(node.0);
				writer.option(part.as_deref(), Writer::str);
				writer.str(target);
				writer.f32(*weight);
			}
			Self::SetPartOffset {
				node,
				part,
				offset,
				seconds,
			} => {
				writer.u8(SET_PART_OFFSET);
				writer.u32(node.0);
				writer.str(part);
				writer.transform(offset);
				writer.f32(*seconds);
			}
			Self::SetMaterial {
				node,
				part,
				material,
			} => {
				writer.u8(SET_MATERIAL);
				writer.u32(node.0);
				writer.option(part.as_deref(), Writer::str);
				write_material(writer, material);
			}
			Self::SetBlend { node, part, blend } => {
				writer.u8(SET_BLEND);
				writer.u32(node.0);
				writer.option(part.as_deref(), Writer::str);
				writer.u8(match blend {
					Blend::Normal => 0,
					Blend::Additive => 1,
				});
			}
			Self::SetWetness {
				node,
				part,
				wetness,
			} => {
				writer.u8(SET_WETNESS);
				writer.u32(node.0);
				writer.option(part.as_deref(), Writer::str);
				writer.f32(*wetness);
			}
			Self::SetStyle(style) => {
				if let Shading::Print(print) = &style.shading {
					writer.u8(SET_STYLE_PRINT);
					write_style_print(writer, print, style.ink);
				} else {
					writer.u8(SET_STYLE);
					write_style(writer, style);
				}
			}
			Self::SetInk { node, part, ink } => {
				writer.u8(SET_INK);
				writer.u32(node.0);
				writer.option(part.as_deref(), Writer::str);
				writer.option(ink.weight, Writer::f32);
				writer.option(ink.color, |writer, color| writer.floats(&color));
			}
			Self::SetPrint {
				node,
				target,
				print,
			} => {
				writer.u8(SET_PRINT);
				writer.u32(node.0);
				match target {
					PrintTarget::All => writer.u8(0),
					PrintTarget::Part(name) => {
						writer.u8(1);
						writer.str(name);
					}
					PrintTarget::Material(name) => {
						writer.u8(2);
						writer.str(name);
					}
				}

				write_print_override(writer, print);
			}
			Self::SetShadow { node, cast } => {
				writer.u8(SET_SHADOW);
				writer.u32(node.0);
				writer.bool(*cast);
			}
			Self::Attach { node, target, bone } => {
				writer.u8(ATTACH);
				writer.u32(node.0);
				writer.u32(target.0);
				writer.str(bone);
			}
			Self::SetCamera {
				transform,
				fov_y,
				near,
				far,
			} => {
				writer.u8(SET_CAMERA);
				writer.transform(transform);
				writer.floats(&[*fov_y, *near, *far]);
			}
			Self::SetCameraMatrices { view, projection } => {
				writer.u8(SET_CAMERA_MATRICES);
				writer.floats(view);
				writer.floats(projection);
			}
			Self::SetLight(light) => {
				writer.u8(if light.camera_space {
					SET_LIGHT_CAMERA
				} else {
					SET_LIGHT
				});

				writer.floats(&light.direction);
				writer.floats(&light.color);
				writer.floats(&[light.intensity, light.ambient, light.shadow]);
			}
			Self::SetBackdrop(backdrop) => {
				writer.u8(SET_BACKDROP);
				match backdrop {
					Backdrop::Transparent => writer.u8(0),
					Backdrop::Color(color) => {
						writer.u8(1);
						writer.floats(color);
					}
					Backdrop::Camera => writer.u8(2),
					Backdrop::Sky => writer.u8(3),
				}
			}
			Self::SetExposure(exposure) => {
				writer.u8(SET_EXPOSURE);
				writer.f32(*exposure);
			}
			Self::Raycast {
				request,
				origin,
				direction,
				max_distance,
			} => {
				writer.u8(RAYCAST);
				writer.u32(request.0);
				writer.floats(origin);
				writer.floats(direction);
				writer.f32(*max_distance);
			}
			Self::RaycastScreen { request, x, y } => {
				writer.u8(RAYCAST_SCREEN);
				writer.u32(request.0);
				writer.floats(&[*x, *y]);
			}
			Self::SetPostProcess(cfg) => {
				writer.u8(SET_POST_PROCESS);
				writer.bool(cfg.hdr);
				writer.u8(cfg.tonemap as u8);
				writer.bool(cfg.bloom.enabled);
				writer.floats(&[
					cfg.bloom.threshold,
					cfg.bloom.soft_knee,
					cfg.bloom.intensity,
				]);
				writer.u8(cfg.bloom.mip_count);
				writer.bool(cfg.auto_exposure.enabled);
				writer.floats(&[
					cfg.auto_exposure.min_ev,
					cfg.auto_exposure.max_ev,
					cfg.auto_exposure.adaptation_speed_up,
					cfg.auto_exposure.adaptation_speed_down,
					cfg.auto_exposure.key_value,
				]);
				writer.u8(cfg.anti_aliasing as u8);
				writer.option(cfg.local_exposure, write_local_exposure);
				writer.option(cfg.contact_shadows, |writer, shadows| {
					writer.floats(&[shadows.sky, shadows.sun]);
				});
				writer.option(cfg.adaptation, write_adaptation);
			}
			Self::SetPunctualLights(lights) => {
				writer.u8(SET_PUNCTUAL_LIGHTS);
				writer.u32(lights.len() as u32);
				for light in lights {
					match light.kind {
						PunctualLightKind::Point => writer.u8(0),
						PunctualLightKind::Spot {
							inner_cone,
							outer_cone,
						} => {
							writer.u8(1);
							writer.floats(&[inner_cone, outer_cone]);
						}
						PunctualLightKind::AreaRect { width, height } => {
							writer.u8(2);
							writer.floats(&[width, height]);
						}
					}

					writer.floats(&light.position);
					writer.floats(&light.direction);
					writer.floats(&light.color);
					writer.floats(&[light.intensity, light.range]);
					writer.bool(light.casts_shadow);
				}
			}
			Self::SetShadows(cfg) => {
				writer.u8(SET_SHADOWS);
				writer.bool(cfg.enabled);
				writer.u8(cfg.cascades);
				writer.u32(cfg.resolution);
				writer.floats(&[
					cfg.max_distance,
					cfg.split_lambda,
					cfg.depth_bias,
					cfg.normal_bias,
					cfg.pcf_radius,
					cfg.sun_width,
				]);
			}
			Self::SetEnvironmentProbe(probe) => {
				writer.u8(SET_ENVIRONMENT_PROBE);
				writer.option(*probe, |writer, probe| {
					for coeff in &probe.sh {
						writer.floats(coeff);
					}

					writer.f32(probe.intensity);
				});
			}
			Self::SetSky(sky) => {
				writer.u8(SET_SKY);
				writer.option(*sky, |writer, sky| {
					writer.floats(&sky.toward_sun);
					writer.f32(sky.sun_radius);
					writer.floats(&sky.sun_illuminance);
					writer.f32(sky.sky_illuminance);
					writer.floats(&sky.zenith);
					writer.floats(&sky.horizon);
					writer.f32(sky.zenith_height);
					writer.floats(&sky.cloud);
					writer.f32(sky.blend);
					writer.floats(&sky.glow);
					writer.floats(&sky.ground);
					writer.floats(&[sky.visibility, sky.haze_start]);
					writer.floats(&[sky.haze_light, sky.ev100]);
				});
			}
		}
	}

	#[allow(clippy::too_many_lines)]
	fn read(reader: &mut Reader<'_>) -> Result<Self, DecodeError> {
		use crate::MAX_NAME_BYTES as NAME;
		let tag = reader.u8()?;
		Ok(match tag {
			LOAD_ASSET => Self::LoadAsset {
				asset: AssetId(reader.u32()?),
				path: reader.str(crate::MAX_PATH_BYTES)?,
			},
			UNLOAD_ASSET => Self::UnloadAsset {
				asset: AssetId(reader.u32()?),
			},
			SPAWN => Self::Spawn {
				node: NodeId(reader.u32()?),
				asset: reader.option(|reader| reader.u32().map(AssetId))?,
				parent: reader.option(|reader| reader.u32().map(NodeId))?,
			},
			REMOVE => Self::Remove {
				node: NodeId(reader.u32()?),
			},
			SET_TRANSFORM => Self::SetTransform {
				node: NodeId(reader.u32()?),
				transform: reader.transform()?,
			},
			EASE_TRANSFORM => Self::EaseTransform {
				node: NodeId(reader.u32()?),
				transform: reader.transform()?,
				seconds: reader.f32()?,
				easing: read_easing(reader)?,
			},
			SET_VISIBLE => Self::SetVisible {
				node: NodeId(reader.u32()?),
				visible: reader.bool()?,
			},
			SET_PART_VISIBLE => Self::SetPartVisible {
				node: NodeId(reader.u32()?),
				part: reader.str(NAME)?,
				visible: reader.bool()?,
			},
			PLAY | PLAY_EASED => Self::Play {
				node: NodeId(reader.u32()?),
				play: read_play(reader, tag == PLAY_EASED)?,
			},
			STOP => Self::Stop {
				node: NodeId(reader.u32()?),
				fade: reader.f32()?,
			},
			SET_MORPH_WEIGHT => Self::SetMorphWeight {
				node: NodeId(reader.u32()?),
				part: reader.option(|reader| reader.str(NAME))?,
				target: reader.str(NAME)?,
				weight: reader.f32()?,
			},
			SET_PART_OFFSET => Self::SetPartOffset {
				node: NodeId(reader.u32()?),
				part: reader.str(NAME)?,
				offset: reader.transform()?,
				seconds: reader.f32()?,
			},
			SET_MATERIAL => Self::SetMaterial {
				node: NodeId(reader.u32()?),
				part: reader.option(|reader| reader.str(NAME))?,
				material: read_material(reader)?,
			},
			SET_BLEND => Self::SetBlend {
				node: NodeId(reader.u32()?),
				part: reader.option(|reader| reader.str(NAME))?,
				blend: match reader.u8()? {
					0 => Blend::Normal,
					1 => Blend::Additive,
					_ => return Err(DecodeError("an unknown blend")),
				},
			},
			SET_WETNESS => Self::SetWetness {
				node: NodeId(reader.u32()?),
				part: reader.option(|reader| reader.str(NAME))?,
				wetness: reader.f32()?,
			},
			SET_STYLE => Self::SetStyle(read_style(reader)?),
			SET_STYLE_PRINT => Self::SetStyle(read_style_print(reader)?),
			SET_INK => Self::SetInk {
				node: NodeId(reader.u32()?),
				part: reader.option(|reader| reader.str(NAME))?,
				ink: PartInk {
					weight: reader.option(Reader::f32)?,
					color: reader.option(Reader::floats)?,
				},
			},
			SET_PRINT => {
				let node = NodeId(reader.u32()?);
				let target = match reader.u8()? {
					0 => PrintTarget::All,
					1 => PrintTarget::Part(reader.str(NAME)?),
					2 => PrintTarget::Material(reader.str(NAME)?),
					_ => return Err(DecodeError("an unknown print target")),
				};

				Self::SetPrint {
					node,
					target,
					print: read_print_override(reader)?,
				}
			}
			SET_SHADOW => Self::SetShadow {
				node: NodeId(reader.u32()?),
				cast: reader.bool()?,
			},
			ATTACH => Self::Attach {
				node: NodeId(reader.u32()?),
				target: NodeId(reader.u32()?),
				bone: reader.str(NAME)?,
			},
			SET_CAMERA => {
				let transform = reader.transform()?;
				let [fov_y, near, far] = reader.floats()?;
				Self::SetCamera {
					transform,
					fov_y,
					near,
					far,
				}
			}
			SET_CAMERA_MATRICES => Self::SetCameraMatrices {
				view: reader.floats()?,
				projection: reader.floats()?,
			},
			SET_LIGHT | SET_LIGHT_CAMERA => {
				let direction = reader.floats()?;
				let color = reader.floats()?;
				let [intensity, ambient, shadow] = reader.floats()?;
				Self::SetLight(Light {
					direction,
					color,
					intensity,
					ambient,
					shadow,
					camera_space: tag == SET_LIGHT_CAMERA,
				})
			}
			SET_BACKDROP => Self::SetBackdrop(match reader.u8()? {
				0 => Backdrop::Transparent,
				1 => Backdrop::Color(reader.floats()?),
				2 => Backdrop::Camera,
				3 => Backdrop::Sky,
				_ => return Err(DecodeError("an unknown background")),
			}),

			SET_EXPOSURE => Self::SetExposure(reader.f32()?),
			RAYCAST => Self::Raycast {
				request: RequestId(reader.u32()?),
				origin: reader.floats()?,
				direction: reader.floats()?,
				max_distance: reader.f32()?,
			},
			RAYCAST_SCREEN => {
				let request = RequestId(reader.u32()?);
				let [x, y] = reader.floats()?;
				Self::RaycastScreen { request, x, y }
			}
			SET_POST_PROCESS => {
				let hdr = reader.bool()?;
				let tonemap = match reader.u8()? {
					0 => ToneMapper::PbrNeutral,
					1 => ToneMapper::AgX,
					2 => ToneMapper::AcesFitted,
					3 => ToneMapper::Reinhard,
					4 => ToneMapper::AgXMediumHighContrast,
					_ => return Err(DecodeError("an unknown tonemapper")),
				};

				let bloom_enabled = reader.bool()?;
				let [threshold, soft_knee, intensity] = reader.floats()?;
				let mip_count = reader.u8()?;
				let ae_enabled = reader.bool()?;
				let [
					min_ev,
					max_ev,
					adaptation_speed_up,
					adaptation_speed_down,
					key_value,
				] = reader.floats()?;

				let anti_aliasing = match reader.u8()? {
					0 => AntiAliasing::Samples,
					1 => AntiAliasing::OverTime,
					_ => return Err(DecodeError("an unknown kind of anti-aliasing")),
				};

				Self::SetPostProcess(PostProcessConfig {
					hdr,
					tonemap,
					anti_aliasing,
					local_exposure: reader.option(read_local_exposure)?,
					contact_shadows: reader.option(|reader| {
						let [sky, sun] = reader.floats()?;
						Ok(ContactShadows { sky, sun })
					})?,
					adaptation: reader.option(read_adaptation)?,
					bloom: BloomConfig {
						enabled: bloom_enabled,
						threshold,
						soft_knee,
						intensity,
						mip_count,
					},
					auto_exposure: AutoExposureConfig {
						enabled: ae_enabled,
						min_ev,
						max_ev,
						adaptation_speed_up,
						adaptation_speed_down,
						key_value,
					},
				})
			}
			SET_PUNCTUAL_LIGHTS => {
				let count = reader.u32()? as usize;
				if count > crate::MAX_PUNCTUAL_LIGHTS {
					return Err(DecodeError("too many punctual lights"));
				}

				// Each light takes at least 46 bytes; reject oversized counts before allocation.
				if count > reader.bytes.len() / 46 + 1 {
					return Err(DecodeError("it ends early"));
				}

				let mut lights = Vec::with_capacity(count);
				for _ in 0..count {
					let kind = match reader.u8()? {
						0 => PunctualLightKind::Point,
						1 => {
							let [inner_cone, outer_cone] = reader.floats()?;
							PunctualLightKind::Spot {
								inner_cone,
								outer_cone,
							}
						}
						2 => {
							let [width, height] = reader.floats()?;
							PunctualLightKind::AreaRect { width, height }
						}
						_ => return Err(DecodeError("an unknown punctual light kind")),
					};

					let position = reader.floats()?;
					let direction = reader.floats()?;
					let color = reader.floats()?;
					let [intensity, range] = reader.floats()?;
					let casts_shadow = reader.bool()?;
					lights.push(PunctualLight {
						kind,
						position,
						direction,
						color,
						intensity,
						range,
						casts_shadow,
					});
				}

				Self::SetPunctualLights(lights)
			}
			SET_SHADOWS => {
				let enabled = reader.bool()?;
				let cascades = reader.u8()?;
				let resolution = reader.u32()?;
				let [
					max_distance,
					split_lambda,
					depth_bias,
					normal_bias,
					pcf_radius,
					sun_width,
				] = reader.floats()?;
				Self::SetShadows(ShadowConfig {
					enabled,
					cascades,
					resolution,
					max_distance,
					split_lambda,
					depth_bias,
					normal_bias,
					pcf_radius,
					sun_width,
				})
			}
			SET_ENVIRONMENT_PROBE => {
				let probe = reader.option(|reader| {
					let mut sh = [[0.0_f32; 3]; 9];
					for coeff in &mut sh {
						*coeff = reader.floats()?;
					}

					let intensity = reader.f32()?;
					Ok(EnvironmentProbe { sh, intensity })
				})?;
				Self::SetEnvironmentProbe(probe)
			}
			SET_SKY => Self::SetSky(reader.option(|reader| {
				Ok(Sky {
					toward_sun: reader.floats()?,
					sun_radius: reader.f32()?,
					sun_illuminance: reader.floats()?,
					sky_illuminance: reader.f32()?,
					zenith: reader.floats()?,
					horizon: reader.floats()?,
					zenith_height: reader.f32()?,
					cloud: reader.floats()?,
					blend: reader.f32()?,
					glow: reader.floats()?,
					ground: reader.floats()?,
					visibility: reader.f32()?,
					haze_start: reader.f32()?,
					haze_light: reader.f32()?,
					ev100: reader.f32()?,
				})
			})?),
			_ => return Err(DecodeError("an unknown op")),
		})
	}
}

impl Event {
	/// Writes the event as its tag, then its fields in declaration order.
	fn write(&self, writer: &mut Writer) {
		match self {
			Self::AssetLoaded { asset, clips } => {
				writer.u8(ASSET_LOADED);
				writer.u32(asset.0);
				writer.u32(clips.len() as u32);
				for clip in clips {
					writer.str(clip);
				}
			}
			Self::AssetFailed { asset, message } => {
				writer.u8(ASSET_FAILED);
				writer.u32(asset.0);
				writer.str(message);
			}
			Self::AnimationFinished { node, clip } => {
				writer.u8(ANIMATION_FINISHED);
				writer.u32(node.0);
				writer.str(clip);
			}
			Self::RaycastHits { request, hits } => {
				writer.u8(RAYCAST_HITS);
				writer.u32(request.0);
				writer.u32(hits.len() as u32);
				for hit in hits {
					writer.u32(hit.node.0);
					writer.str(&hit.part);
					writer.f32(hit.distance);
					writer.floats(&hit.point);
					writer.floats(&hit.normal);
				}
			}
		}
	}

	fn read(reader: &mut Reader<'_>) -> Result<Self, DecodeError> {
		use crate::MAX_NAME_BYTES as NAME;
		let count = |reader: &mut Reader<'_>| {
			let count = reader.u32()? as usize;

			if count > crate::MAX_OPS {
				return Err(DecodeError("a list is longer than the limit"));
			}

			Ok(count)
		};
		Ok(match reader.u8()? {
			ASSET_LOADED => {
				let asset = AssetId(reader.u32()?);
				let clips = (0..count(reader)?)
					.map(|_| reader.str(NAME))
					.collect::<Result<_, _>>()?;
				Self::AssetLoaded { asset, clips }
			}
			ASSET_FAILED => Self::AssetFailed {
				asset: AssetId(reader.u32()?),
				message: reader.str(usize::from(u16::MAX))?,
			},
			ANIMATION_FINISHED => Self::AnimationFinished {
				node: NodeId(reader.u32()?),
				clip: reader.str(NAME)?,
			},
			RAYCAST_HITS => {
				let request = RequestId(reader.u32()?);
				let hits = (0..count(reader)?)
					.map(|_| {
						Ok(Hit {
							node: NodeId(reader.u32()?),
							part: reader.str(NAME)?,
							distance: reader.f32()?,
							point: reader.floats()?,
							normal: reader.floats()?,
						})
					})
					.collect::<Result<_, _>>()?;
				Self::RaycastHits { request, hits }
			}
			_ => return Err(DecodeError("an unknown event")),
		})
	}
}

/// Encodes a batch of ops for [`decode_ops`].
pub fn encode_ops(ops: &[Op]) -> Vec<u8> {
	let mut writer = Writer(Vec::with_capacity(9 + ops.len() * 32));
	writer.0.extend_from_slice(OPS_MAGIC);
	writer.u8(VERSION);
	writer.u32(ops.len() as u32);

	for op in ops {
		op.write(&mut writer);
	}

	writer.0
}

/// Decodes a batch written by [`encode_ops`]. Values are not bounded yet:
/// apply [`Op::sanitized`] to ops from code you do not trust.
pub fn decode_ops(bytes: &[u8]) -> Result<Vec<Op>, DecodeError> {
	if bytes.len() > crate::MAX_BATCH_BYTES {
		return Err(DecodeError("it is larger than the limit"));
	}

	let mut reader = Reader { bytes };
	let count = reader.header(*OPS_MAGIC)?;
	// The shortest op (`SetBackdrop(Transparent)`) takes two bytes, so a count
	// the remaining bytes cannot hold fails before allocating for it.
	if count > reader.bytes.len() / 2 {
		return Err(DecodeError("it ends early"));
	}

	let mut ops = Vec::with_capacity(count);

	for _ in 0..count {
		ops.push(Op::read(&mut reader)?);
	}

	if !reader.bytes.is_empty() {
		return Err(DecodeError("bytes are left over"));
	}

	Ok(ops)
}

/// Encodes a batch of events for [`decode_events`].
pub fn encode_events(events: &[Event]) -> Vec<u8> {
	let mut writer = Writer(Vec::with_capacity(9 + events.len() * 32));
	writer.0.extend_from_slice(EVENTS_MAGIC);
	writer.u8(VERSION);
	writer.u32(events.len() as u32);

	for event in events {
		event.write(&mut writer);
	}

	writer.0
}

/// Decodes a batch written by [`encode_events`].
pub fn decode_events(bytes: &[u8]) -> Result<Vec<Event>, DecodeError> {
	let mut reader = Reader { bytes };
	let count = reader.header(*EVENTS_MAGIC)?;

	if count > reader.bytes.len() / 5 + 1 {
		return Err(DecodeError("it ends early"));
	}

	let mut events = Vec::with_capacity(count);

	for _ in 0..count {
		events.push(Event::read(&mut reader)?);
	}

	if !reader.bytes.is_empty() {
		return Err(DecodeError("bytes are left over"));
	}

	Ok(events)
}
