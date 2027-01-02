//! A scene's [`Sky`]: what it lights the scene with, the environment map made
//! from it, and what the shader draws behind the scene.
//!
//! The sky is one function of direction, the one the camera sees in the RPG
//! game's Blender scenes. It is written twice: here, where it gives the shade's
//! light, and in `shader/sky.wgsl`, where it is drawn and fills the environment
//! map. Nothing is read back from the GPU.

mod air;
mod clouds;
mod gpu;

use glam::Vec3;
use glam::Vec4Swizzles as _;

use self::clouds::Clouds;
pub(crate) use self::gpu::SceneSky;
pub(crate) use self::gpu::SkyShared;
use crate::environment::Harmonics;
use crate::protocol::Sky;

/// How far each ring of the glow reaches from the sun, as a distance between
/// unit vectors, and how bright it is in the middle.
const GLOW: [(f32, f32); 3] = [(0.45, 0.39), (0.21, 1.02), (0.081, 3.27)];
/// How much an eye makes of linear red, green, and blue.
pub(crate) const LUMINANCE: Vec3 = Vec3::new(0.2126, 0.7152, 0.0722);
/// The largest half float.
const HALF_MAX: f32 = 65_504.0;
/// The least light a sky gives level ground, in lux: far too little to see, and
/// enough to divide by.
const DARKEST: f32 = 1.0e-6;
/// Contrast falls to 2% over the visibility: `exp(-3.912)`.
const TWO_PERCENT: f32 = 3.912;

/// `Sky` in `shader/sky.wgsl`, field for field.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct SkyUniform {
	/// The colour straight up, and the sine of the height where it takes over.
	zenith: [f32; 4],
	/// The horizon's colour, and how many times more the zenith counts where the
	/// two blend.
	horizon: [f32; 4],
	/// A cloud's colour, and how much of the sky near the horizon clouds cover.
	cloud: [f32; 4],
	/// What the air adds next to the sun, and [`Sky::blend`].
	glow: [f32; 4],
	/// Towards the sun, and one over the zenith's fourth value.
	toward_sun: [f32; 4],
	/// The light the ground sends up.
	ground: [f32; 4],
}

impl SkyUniform {
	/// The sky's own colours, before anything says how bright they are.
	fn new(sky: &Sky) -> Self {
		let four = |[r, g, b]: [f32; 3], w| [r, g, b, w];
		let brighter = brightness(sky.horizon.into()) / brightness(sky.zenith.into());

		Self {
			zenith: four(sky.zenith, sky.zenith_height),
			horizon: four(sky.horizon, brighter.powf(sky.blend)),
			cloud: four(sky.cloud, Clouds::get().near_horizon),
			glow: four(sky.glow, sky.blend),
			toward_sun: four(sky.toward_sun, sky.zenith_height.recip()),
			ground: [0.0; 4],
		}
	}

	/// The same sky, `strength` times as bright.
	fn scaled(self, strength: f32) -> Self {
		let scale = |[r, g, b, w]: [f32; 4]| [r * strength, g * strength, b * strength, w];

		Self {
			zenith: scale(self.zenith),
			horizon: scale(self.horizon),
			cloud: scale(self.cloud),
			glow: scale(self.glow),
			toward_sun: self.toward_sun,
			ground: scale(self.ground),
		}
	}

	/// The sky in `direction`, a unit vector, where clouds cover `cover` of it.
	fn color(&self, direction: Vec3, cover: f32) -> Vec3 {
		let height = (direction.y / self.zenith[3]).clamp(0.0, 1.0);
		let apart = direction.distance(rgb(self.toward_sun));
		self.without_glow(height, cover) + rgb(self.glow) * glow_at(apart)
	}

	/// The sky's own colour at `height`, from 0 at the horizon to 1 where the
	/// zenith's colour has taken over.
	fn without_glow(&self, height: f32, cover: f32) -> Vec3 {
		let horizon = held_back(1.0 - height, self.horizon[3]);
		let clear = rgb(self.zenith).lerp(rgb(self.horizon), horizon);
		let cloud = rgb(self.cloud);
		let brighter = (brightness(cloud) / brightness(clear)).powf(self.glow[3]);
		clear.lerp(cloud, held_back(cover, brighter))
	}

	/// The sky in `direction`, or the ground below the horizon.
	pub fn all_around(&self, direction: Vec3) -> Vec3 {
		if direction.y < 0.0 {
			rgb(self.ground)
		} else {
			self.color(direction, Clouds::get().cover(direction))
		}
	}
}

/// How bright the glow is `apart` from the sun, as a distance between unit
/// vectors.
fn glow_at(apart: f32) -> f32 {
	GLOW.iter()
		.map(|(reach, strength)| {
			let near = 1.0 - (apart / reach).clamp(0.0, 1.0);
			strength * near * near * near * (near * (near * 6.0 - 15.0) + 10.0)
		})
		.sum()
}

/// `part` of a blend, from 0 to 1, when it counts `times` less than the rest.
fn held_back(part: f32, times: f32) -> f32 {
	part / (part + (1.0 - part) * times)
}

/// How bright `color` looks, and never nothing.
fn brightness(color: Vec3) -> f32 {
	color.dot(LUMINANCE).max(1.0e-6)
}

fn rgb(value: [f32; 4]) -> Vec3 {
	glam::Vec4::from(value).xyz()
}

/// What a [`Sky`] comes to, in the units the shader works in: light times the
/// sky's `pre_exposure`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SkyLight {
	/// The sky as the environment map holds it. The map is [`Self::strength`]
	/// too dark, so that a change of exposure does not redraw it.
	map: SkyUniform,
	/// What everything read from the environment is multiplied by.
	pub strength: f32,
	/// The shade's light, before `strength`.
	pub irradiance: [[f32; 4]; 9],
	/// The sun's light on a surface that faces it.
	pub sun: Vec3,
	/// Towards the sun.
	pub toward_sun: Vec3,
	/// What light in lux or candelas is multiplied by, to be exposed.
	pub pre_exposure: f32,
	/// Half the sun's width, in radians.
	sun_radius: f32,
	/// The haze's density, per metre.
	haze: f32,
	/// [`Sky::haze_start`].
	haze_start: f32,
	/// [`Sky::haze_light`].
	haze_light: f32,
}

impl SkyLight {
	pub fn new(sky: &Sky) -> Self {
		let clouds = Clouds::get();
		let mut map = SkyUniform::new(sky);
		let mut around = Harmonics::default();
		let mut level = Vec3::ZERO;

		for patch in &clouds.patches {
			let color = map.color(patch.direction, patch.cover);
			around.add(patch.direction, color, patch.solid_angle);
			level += color * patch.direction.y * patch.solid_angle;
		}

		let scale = sky.sky_illuminance.max(DARKEST) / brightness(level);

		// Open ground gets the whole sky and the sun at its height, and sends
		// back its own colour of it, the same way in every direction.
		let sun = Vec3::from(sky.sun_illuminance) * sky.toward_sun[1].max(0.0) / scale;
		let ground = Vec3::from(sky.ground) * (sun + level) / std::f32::consts::PI;
		map.ground = ground.min(Vec3::splat(HALF_MAX)).extend(0.0).to_array();

		for patch in &clouds.patches {
			let down = patch.direction * Vec3::new(1.0, -1.0, 1.0);
			around.add(down, rgb(map.ground), patch.solid_angle);
		}

		let pre_exposure = sky.pre_exposure();

		Self {
			map,
			strength: scale * pre_exposure,
			irradiance: around.irradiance(),
			sun: Vec3::from(sky.sun_illuminance) * pre_exposure,
			toward_sun: sky.toward_sun.into(),
			pre_exposure,
			sun_radius: sky.sun_radius,
			haze: TWO_PERCENT / sky.visibility,
			haze_start: sky.haze_start,
			haze_light: sky.haze_light,
		}
	}

	/// What light in candelas a square metre is multiplied by to stand among
	/// the environment's, which [`Self::strength`] still scales.
	pub fn per_nit(&self) -> f32 {
		self.pre_exposure / self.strength
	}

	/// The sky as the environment map holds it: [`Self::strength`] too dark.
	pub fn as_mapped(&self) -> &SkyUniform {
		&self.map
	}

	/// The sky as the shader draws it.
	pub fn drawn(&self) -> SkyUniform {
		self.map.scaled(self.strength)
	}

	/// `Globals::air` in the shader.
	pub fn air(&self) -> [f32; 4] {
		[
			self.sun_radius,
			self.pre_exposure,
			self.haze,
			self.haze_light,
		]
	}

	/// `Globals::clear_air` in the shader: what the haze would take from a ray
	/// by [`Sky::haze_start`], if it began at the viewer.
	pub fn clear_air(&self) -> f32 {
		self.haze * self.haze_start
	}
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
