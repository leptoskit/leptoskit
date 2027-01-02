//! Optional water for one horizontal plane, in metres, Y up.
//! A scene sky supplies the reflections, diffuse light and haze. Without
//! one, give the surface a linear, filterable equirectangular panorama, or a
//! picture of one. Use [`Renderer::render_with_water`] in place of
//! [`Renderer::render`]. A game in `leptoskit_game` puts its [`Water`] in its
//! world instead, and that is all.

mod hull;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
pub use hull::Hull;
mod floating;
mod simulation;
mod sky;
use super::*;
use bytemuck::Zeroable;
pub use floating::{Floater, Sample};
pub use simulation::Disturbance;
use simulation::{Field, Impact, Simulation};
use sky::Sky;

use crate::ibl::HdrImage;

impl Renderer {
	/// Draw one above-water perspective view. Enable post-processing for
	/// linear HDR water. Without it the renderer uses plain water.
	pub fn render_with_water(
		&mut self,
		target: &RenderTarget<'_>,
		water: &mut Water,
	) -> Result<FrameStats, Error> {
		self.render_frame(target, Output::Surface(water))
	}

	/// [`Self::render_to_rgba`], with the scene's water.
	#[cfg(not(target_arch = "wasm32"))]
	pub fn render_to_rgba_with_water(
		&mut self,
		width: u32,
		height: u32,
		water: &mut Water,
	) -> Result<Vec<u8>, Error> {
		self.draw_to_rgba(width, height, Some(water))
	}

	/// Whether `water` can be drawn from where the scene's camera is: above the
	/// surface, with perspective, and without relief print. If not,
	/// [`Self::render_with_water`] returns an error, and [`Self::render`] draws
	/// the scene without the water.
	pub fn can_draw_water(&self, water: &Water) -> bool {
		let (view, projection) = self.world.camera.matrices(1.);
		!matches!(self.world.settings.style.shading, Shading::Print(_))
			&& water.is_under(view, projection)
	}
}
use glam::Vec2;
use wgpu::TextureFormat as Format;
use wgpu::TextureUsages as Usage;

const GRAVITY: f32 = 9.81;
const SPRAY_LIMIT: usize = 32;
const MAX_BEAD_RADIUS: f32 = 0.006;
const MAX_RELEASE_SPEED: f32 = 4.;
const STROKE_LIMIT: usize = 4;
const STROKE_LIFETIME: f32 = 3.;
const DROPS: u32 = 8;
const SPLASH_TRIANGLES: u32 = DROPS + 32 * 2;
const DROP_LIFETIME: f32 = 0.72;
const SPLASH_THRESHOLD: f32 = 0.55;

const POOL_LIFETIME: f32 = 90.;
const DRYING_RATE: f32 = 0.002;

/// Optical properties. Colours are linear RGB factors, independent of light level.
/// Start with [`Optics::TIDAL_CREEK`] and override individual fields.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Optics {
	/// Beer–Lambert extinction coefficients in inverse metres.
	pub absorption: Vec3,
	/// Diffuse reflectance of optically deep water.
	pub scatter: Vec3,
	/// Reflectance of material lifted by shallow impacts.
	pub sediment: Vec3,
	/// Reflectance of bubbles and spray.
	pub foam: Vec3,
	/// Reflectance of the thin shoreline film.
	pub scum: Vec3,
	/// Multiplier on light returning from the submerged bed.
	pub bed_tint: Vec3,
	/// Sky reflection tint when looking down into the water.
	pub sky_tint: Vec3,
	/// Sky reflection tint at the horizon.
	pub grazing_tint: Vec3,
}

impl Optics {
	/// Brown silt hides the bed beyond a hand's depth.
	pub const TIDAL_CREEK: Self = Self {
		absorption: Vec3::new(15., 17., 29.),
		scatter: Vec3::new(0.149, 0.106, 0.041),
		sediment: Vec3::new(0.37, 0.18, 0.058),
		foam: Vec3::new(0.75, 0.65, 0.49),
		scum: Vec3::new(0.32, 0.213, 0.105),
		bed_tint: Vec3::new(0.43, 0.41, 0.36),
		sky_tint: Vec3::new(0.44, 0.355, 0.25),
		grazing_tint: Vec3::splat(0.92),
	};
}

/// Source of local reflections. Misses always fall back to the sky.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum Reflection {
	/// A reduced-resolution reflected camera also sees off-screen geometry.
	#[default]
	Planar,
	/// Trace against the main camera's visible depth only.
	ScreenSpace,
}

/// Pixel and simulation budgets for the water passes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Quality {
	/// Half-width mirror with a vertically filtered reflection.
	#[default]
	Full,
	/// Quarter-resolution mirror.
	Mobile,
	/// Analytic surface, including on devices without compute.
	Plain,
}

/// Retain one per moving object. Its drying line follows the object's
/// vertical movement. Static banks can opt into the shared tide mark
/// with [`crate::ProceduralMaterial::tidal`].
#[derive(Default, Clone, Copy, Debug)]
pub struct WetSurface {
	height: f32,
}

impl WetSurface {
	/// Record a circular footprint for this frame. Give the lowest point,
	/// radius and time since the previous update. Up to eight objects can
	/// register before each draw. The water mark recedes by 2 mm per second.
	pub fn update(&mut self, water: &mut Water, base: Vec3, radius: f32, seconds: f32) -> bool {
		if !base.is_finite()
			|| !radius.is_finite()
			|| radius <= 0.
			|| !seconds.is_finite()
			|| seconds < 0.
		{
			return false;
		}

		let centre = Vec2::new(base.x, base.z);
		let level = water.sample(centre).height;
		self.height = (self.height - DRYING_RATE * seconds)
			.max(level - base.y)
			.max(0.);

		if self.height == 0. || water.tracked == water.wet.len() {
			return false;
		}

		water.wet[water.tracked] = Vec4::new(base.x, base.z, radius, base.y + self.height);
		water.tracked += 1;
		true
	}
}

/// A retained water surface. Only this object owns water-specific GPU resources.
pub struct Water {
	wet: [Vec4; 8],
	tracked: usize,
	hulls: [Hull; 8],
	hull_count: usize,
	sky: Sky,
	reflection: Reflection,
	surroundings: Option<Surroundings>,
	hdr_scene: Option<wgpu::TextureView>,
	level: f32,
	high_mark: f32,
	// Only bounded ages, lattice offsets and phases reach f32.
	elapsed: f64,
	pools: [Vec4; 16],
	pool_count: usize,
	current: Vec2,
	wind: Vec2,
	swell: f32,
	obstacles: [Vec4; 16],
	obstacle_count: usize,
	quality: Quality,
	optics: Optics,
	spray: Vec<Impact>,
	drips: Vec<simulation::Drip>,
	strokes: Vec<Impact>,
	field: Option<Field>,
	targets: Option<Targets>,
	/// Whether anything but the camera changed between the last two frames.
	is_new: bool,
}

impl Default for Water {
	/// Water that mirrors the scene's own [`crate::Sky`]. Without one, there is
	/// nothing but black above it: see [`Water::under`].
	fn default() -> Self {
		Self::under(&HdrImage {
			width: 1,
			height: 1,
			pixels: vec![[0.0, 0.0, 0.0, 1.0]],
		})
	}
}

impl Water {
	/// The fallback when the scene has no [`crate::Sky`]. A scene sky
	/// takes precedence even when hidden behind a different backdrop.
	/// Linear HDR, longitude increasing from +X toward +Z, north at the top.
	/// A 1x1 texture is sufficient for a uniform sky.
	pub fn new(sky: &wgpu::TextureView) -> Self {
		Self::with_sky(Sky::Texture(sky.clone()))
	}

	/// Water under a picture of the sky, which the first frame sends to the GPU.
	/// It needs no GPU before that, so a game can fill a creek before it has a
	/// window, and the water carries on if the GPU is lost.
	///
	/// The picture faces the same way as one for
	/// [`Renderer::bake_and_set_environment`], and is as bright as the light in the
	/// scene. Waves hide its details: 1024 by 512 pixels are plenty. As with
	/// [`Water::new`], a [`crate::Sky`] in the scene takes its place.
	pub fn under(sky: &HdrImage) -> Self {
		Self::with_sky(Sky::from_picture(sky))
	}

	fn with_sky(sky: Sky) -> Self {
		Self {
			sky,
			wet: [Vec4::ZERO; 8],
			tracked: 0,
			reflection: Reflection::Planar,
			surroundings: None,
			hdr_scene: None,
			hulls: [Hull::zeroed(); 8],
			hull_count: 0,
			level: 0.,
			high_mark: f32::NEG_INFINITY,
			elapsed: 0.,
			pools: [Vec4::ZERO; 16],
			pool_count: 0,
			current: Vec2::new(0.17, 0.04),
			wind: Vec2::new(1.2, 0.3),
			swell: 0.006,
			obstacles: [Vec4::ZERO; 16],
			obstacle_count: 0,
			quality: Quality::Full,
			optics: Optics::TIDAL_CREEK,
			targets: None,
			is_new: true,
			field: None,
			spray: Vec::with_capacity(SPRAY_LIMIT),
			drips: Vec::new(),
			strokes: Vec::new(),
		}
	}

	/// Fill gaps in the reflected scene with the captured banks.
	/// Use [`Renderer::capture_surroundings`] when the light changes.
	/// Plain water skips this lookup.
	#[must_use]
	pub fn surroundings(mut self, banks: &Surroundings) -> Self {
		self.surroundings = Some(banks.clone());
		self
	}

	/// Current and wind velocities in world XZ (m/s), dominant amplitude in metres.
	#[must_use]
	pub fn motion(mut self, current: Vec2, wind: Vec2, swell: f32) -> Self {
		self.current = current.clamp_length_max(5.);
		self.wind = wind.clamp_length_max(30.);
		self.swell = swell.clamp(0., 0.25);
		self
	}

	/// Replaces fixed cylindrical obstacles. At most 16 (centre, radius) pairs.
	pub fn set_posts(&mut self, posts: &[(Vec2, f32)]) -> Result<(), Error> {
		if posts.len() > self.obstacles.len()
			|| posts
				.iter()
				.any(|(p, r)| !p.is_finite() || !r.is_finite() || *r <= 0.)
		{
			return Err(Error::Target("invalid water posts"));
		}
		self.obstacle_count = posts.len();

		for (slot, &(point, radius)) in self.obstacles.iter_mut().zip(posts) {
			*slot = Vec4::new(point.x, point.y, radius, 0.);
		}

		Ok(())
	}

	/// Replaces the up to eight moving waterline masks. Masked cells
	/// reflect waves and the current turns along the nearest hull edge.
	pub fn set_hulls(&mut self, hulls: &[Hull]) -> Result<(), Error> {
		if hulls.len() > self.hulls.len() {
			return Err(Error::Target("too many water hulls"));
		}

		self.hull_count = hulls.len();
		self.hulls[..hulls.len()].copy_from_slice(hulls);
		Ok(())
	}

	fn phase(&self, radians_per_second: f32) -> f32 {
		(self.elapsed * f64::from(radians_per_second)).rem_euclid(std::f64::consts::TAU) as f32
	}

	// Reduce the translation in lattice space before casting to f32.
	// Each octave wraps separately, at the hash period in water.wgsl.
	fn scroll(&self, velocity: Vec2) -> Vec2 {
		let offset = |v: f32| (self.elapsed * f64::from(v)).rem_euclid(512.) as f32;
		Vec2::new(offset(velocity.x), offset(velocity.y))
	}

	fn waves(&self) -> [Vec4; 3] {
		// Wave vectors are expressed in the basis of the main current.
		const MODES: [(Vec2, f32); 3] = [
			(Vec2::new(3.87, 0.), 1.),
			(Vec2::new(4.0271, 3.33674), 0.43),
			(Vec2::new(6.8887, -3.13398), 0.23),
		];
		const DISPERSION: f32 = 0.38;
		let heading = self.current.try_normalize().unwrap_or(Vec2::X);

		MODES.map(|(wave, a)| {
			let k = heading * wave.x + heading.perp() * wave.y;
			let phase =
				-self.phase((GRAVITY * k.length()).sqrt() * DISPERSION + k.dot(self.current));
			Vec4::new(k.x, k.y, a * self.swell, phase)
		})
	}

	/// Sets up a square interaction region and samples world-space bed
	/// heights once. Outside it, the analytic waves continue uninterrupted.
	#[must_use]
	pub fn interactions(mut self, center: Vec2, span: f32, bed: impl Fn(Vec2) -> f32) -> Self {
		let side = if self.quality == Quality::Full {
			384
		} else {
			192
		};

		self.field = Some(Field::new(center, span.clamp(2., 256.), side, bed));
		self.targets = None;
		self
	}

	/// Queues up to 64 finite contacts for the next fixed step.
	/// Returns the number accepted within the active region.
	pub fn disturb(&mut self, contacts: &[Disturbance]) -> usize {
		let Some(field) = &mut self.field else {
			return 0;
		};
		contacts
			.iter()
			.take(simulation::CAPACITY)
			.filter(|d| {
				if !field.push(**d, (self.elapsed % 128.) as f32) {
					return false;
				}
				if d.speed.abs() > SPLASH_THRESHOLD
					&& self.spray.len() + self.drips.len() < SPRAY_LIMIT
				{
					self.spray
						.push(*field.pending.last().expect("accepted contact"));
				}

				true
			})
			.count()
	}

	/// Release one bead from a moving object in metres and metres per second.
	/// Give the actual point of release on the wet edge. On landing it
	/// makes a small ring. The 32 spray slots are shared with splashes.
	/// Release within 3 m above the mean level. Radius is capped at 6 mm
	/// and velocity at 4 m/s per axis. Returns false for invalid releases,
	/// outside the interaction field or when all slots are in use.
	pub fn drip(&mut self, position: Vec3, velocity: Vec3, radius: f32) -> bool {
		let Some(field) = &self.field else {
			return false;
		};

		let at = Vec2::new(position.x, position.z);

		if self.spray.len() + self.drips.len() >= SPRAY_LIMIT
			|| !position.is_finite()
			|| !velocity.is_finite()
			|| !radius.is_finite()
			|| radius <= 0.
			|| !(0. ..=3.).contains(&(position.y - self.level))
			|| (at - field.center).abs().max_element() > field.width * 0.5
		{
			return false;
		}

		self.drips.push(simulation::Drip {
			position,
			velocity: velocity.clamp(
				Vec3::splat(-MAX_RELEASE_SPEED),
				Vec3::splat(MAX_RELEASE_SPEED),
			),
			radius: radius.min(MAX_BEAD_RADIUS),
		});
		true
	}

	/// Shed two counter-rotating eddies as a blade leaves the water.
	/// Supply its centre, half-width in metres and velocity in XZ (m/s).
	/// Up to four strokes can overlap inside the interaction region.
	pub fn stroke(&mut self, position: Vec2, radius: f32, velocity: Vec2) -> bool {
		let Some(field) = &self.field else {
			return false;
		};
		let blade = Disturbance {
			position,
			radius,
			velocity,
			speed: 0.,
		};
		let Some(stroke) = blade.impact(0.) else {
			return false;
		};

		if self.strokes.len() == STROKE_LIMIT
			|| velocity.length_squared() < 0.0001
			|| (position - field.center).abs().max_element() > field.width * 0.5
		{
			return false;
		}

		self.strokes.push(stroke);
		true
	}

	/// Changes the tide, in metres.
	pub fn set_level(&mut self, level: f32) {
		if level.is_finite() {
			self.level = level;
			self.high_mark = self.high_mark.max(level);
		}
	}

	/// Advances surface motion and lets the wet band recede by 2 mm/s.
	pub fn advance(&mut self, seconds: f32) {
		if !seconds.is_finite() || seconds <= 0. {
			return;
		}

		let delta = seconds.min(1.);
		self.elapsed += f64::from(delta);

		for pool in &mut self.pools[..self.pool_count] {
			pool.w = (pool.w + delta).min(POOL_LIFETIME);
		}

		if let Some(field) = &mut self.field {
			field.elapsed = (field.elapsed + seconds).min(4. / 60.);

			self.drips
				.retain_mut(|drop| drop.advance(field, self.level, delta));

			for event in &mut self.spray {
				let age = event.velocity.z;
				event.velocity.z += delta;
				event.reentry(field, age, event.velocity.z);
			}
		}

		self.spray.retain(|e| e.velocity.z < DROP_LIFETIME);

		self.strokes.retain_mut(|stroke| {
			stroke.velocity.z += delta;
			stroke.velocity.z < STROKE_LIFETIME
		});
		self.high_mark = (self.high_mark - DRYING_RATE * seconds).max(self.level);
	}

	/// Adds a water-filled footprint to the wet band. Size is the length
	/// in metres along Z. Returns false when all 16 slots are in use.
	pub fn footprint(&mut self, center: Vec2, length: f32) -> bool {
		let expired = self.pools[..self.pool_count].partition_point(|pool| pool.w >= POOL_LIFETIME);
		self.pools.copy_within(expired..self.pool_count, 0);
		self.pool_count -= expired;

		if !center.is_finite()
			|| !length.is_finite()
			|| length <= 0.
			|| self.pool_count == self.pools.len()
		{
			return false;
		}
		self.pools[self.pool_count] = Vec4::new(center.x, center.y, length, 0.);
		self.pool_count += 1;
		true
	}

	/// Sets the optical properties. Defaults to [`Optics::TIDAL_CREEK`].
	#[must_use]
	pub fn optics(mut self, mut optics: Optics) -> Self {
		optics.absorption = optics.absorption.max(Vec3::ZERO);
		self.optics = optics;
		self
	}

	/// The last linear scene colour, before the display transform.
	/// Read it before rendering the next frame, which can reuse the texture.
	///
	/// With [`AntiAliasing::OverTime`](crate::AntiAliasing::OverTime) it is mixed
	/// with the frames before it. Its alpha then counts those, and is negative
	/// where something moved by itself.
	pub fn hdr_scene(&self) -> Option<&wgpu::TextureView> {
		self.hdr_scene.as_ref()
	}

	/// Selects the reflection method for HDR frames.
	#[must_use]
	pub fn reflection(mut self, reflection: Reflection) -> Self {
		self.reflection = reflection;
		self
	}

	/// Chooses the rendering budget.
	#[must_use]
	pub fn quality(mut self, quality: Quality) -> Self {
		self.quality = quality;
		self
	}
}

impl Water {
	/// Whether a camera looks from above the surface, with perspective.
	fn is_under(&self, view: Mat4, projection: Mat4) -> bool {
		view.inverse().w_axis.y > self.level && projection.w_axis.w == 0.
	}

	fn params(
		&self,
		eye: ViewParams,
		mirror: ViewParams,
		light: crate::Light,
		simulated: bool,
	) -> Params {
		let inv = eye.view.inverse();
		let sun = light_toward(&light, &inv);
		let mut spray = [Impact::zeroed(); SPRAY_LIMIT];
		// The first entries are single beads, the rest whole splashes.
		let (beads, splashes) = spray.split_at_mut(self.drips.len());

		for (record, drop) in beads.iter_mut().zip(&self.drips) {
			record.shape = drop.position.extend(drop.radius);
			record.velocity = drop.velocity.extend(0.);
		}

		splashes[..self.spray.len()].copy_from_slice(&self.spray);

		let mut strokes = [Impact::zeroed(); STROKE_LIMIT];
		strokes[..self.strokes.len()].copy_from_slice(&self.strokes);
		let region = self
			.field
			.as_ref()
			.filter(|_| simulated)
			.map_or(Vec4::ZERO, |field| {
				Vec4::new(
					field.center.x,
					field.center.y,
					field.width,
					field.side as f32,
				)
			});

		Params {
			spray,
			strokes,
			inverse: (eye.projection * eye.view).inverse(),
			projection: eye.projection * eye.view,
			mirror: mirror.projection * mirror.view,
			eye: inv.w_axis.truncate().extend(self.level),
			sun: sun.extend(light.intensity),
			sunlight: Vec3::from_array(light.color).extend(self.tracked as f32),
			absorption: self.optics.absorption.extend(sun_transmission(sun.y)),
			scatter: self.optics.scatter.extend(self.phase(9.)),
			gust: self
				.scroll(self.wind * 0.25)
				.extend(self.phase(0.7).sin())
				.extend(self.strokes.len() as f32),
			breeze: {
				let wind = self.wind * Vec2::new(5., 12.) * 0.21;
				let low = self.scroll(wind);
				let high = self.scroll(wind * 3.7);
				Vec4::new(low.x, low.y, high.x, high.y)
			},
			flecks: {
				let grit = self.scroll(self.current * 22.);
				let glint = self.scroll(self.wind * Vec2::new(17., 44.) * 0.18);
				Vec4::new(grit.x, grit.y, glint.x, glint.y)
			},
			sediment: self.optics.sediment.extend(0.),
			foam: self.optics.foam.extend(self.drips.len() as f32),
			scum: self.optics.scum.extend(0.),
			bed_tint: self.optics.bed_tint.extend(0.),
			sky_tint: self.optics.sky_tint.extend(0.),
			grazing_tint: self.optics.grazing_tint.extend(0.),
			shore: Vec4::new(
				self.high_mark.max(self.level),
				self.pool_count as f32,
				self.obstacle_count as f32,
				self.hull_count as f32,
			),
			pools: self.pools,
			hulls: self.hulls,
			wet: self.wet,
			motion: Vec4::new(self.current.x, self.current.y, self.wind.x, self.wind.y),
			waves: self.waves(),
			obstacles: self.obstacles,
			region,
		}
	}
}

impl ScenePass for Water {
	fn shore(&self) -> [f32; 2] {
		[self.level, self.high_mark.max(self.level)]
	}

	fn is_new(&self) -> bool {
		self.is_new
	}

	/// A planar reflection needs a second view with the bed clipped away.
	fn extra_view(
		&self,
		gpu: &Gpu,
		eye: ViewParams,
		hdr: bool,
	) -> Result<Option<ViewParams>, Error> {
		if !self.is_under(eye.view, eye.projection) {
			return Err(Error::Target(
				"water needs a perspective camera above the surface",
			));
		}

		if !hdr
			|| !gpu.capabilities().supports_compute
			|| self.quality == Quality::Plain
			|| self.reflection == Reflection::ScreenSpace
		{
			return Ok(None);
		}
		// The unresolved slope footprint spreads mostly along the
		// vertical. Keep horizontal samples for thin posts and ropes.
		let scale_x = if self.quality == Quality::Full { 2 } else { 4 };

		let [_, _, w, h] = eye.viewport;
		let (view, projection) = mirrored(&eye, self.level);
		Ok(Some(ViewParams {
			view,
			projection,
			viewport: [
				0.,
				0.,
				(w as u32 / scale_x).max(1) as f32,
				(h as u32 / 4).max(1) as f32,
			],
		}))
	}

	fn prepare(&mut self, gpu: &Gpu, views: &[ViewParams], format: Format, hdr: bool) {
		let eye = views[0];
		let mirror = views.get(1).copied().unwrap_or(eye);
		let dims = |v: ViewParams| [v.viewport[2] as u32, v.viewport[3] as u32];
		let key = (
			dims(eye),
			if views.len() > 1 {
				dims(mirror)
			} else {
				[1, 1]
			},
			format,
			(hdr && self.quality != Quality::Plain && gpu.capabilities().supports_compute)
				.then_some(self.reflection),
		);

		if self
			.targets
			.as_ref()
			.is_none_or(|t| t.key != key || t.surface.generation != gpu.generation())
		{
			// Only the pictures have a size. The waves carry on in another.
			let surface = self
				.targets
				.take()
				.map(|targets| targets.surface)
				.filter(|surface| surface.suits(gpu, key))
				.unwrap_or_else(|| {
					Surface::new(gpu, key, self.field.as_ref().filter(|_| key.3.is_some()))
				});
			self.targets = Some(Targets::new(gpu, key, surface));
		}
	}

	#[allow(clippy::too_many_arguments)]
	/// All the draws use the same uniforms, including the unreflected eye for optics.
	fn record(
		&mut self,
		gpu: &Gpu,
		encoder: &mut wgpu::CommandEncoder,
		frame: &FramePass<'_>,
		instances: &Growable,
		shadows: &Growable,
		morphs: &wgpu::BindGroup,
		output: &wgpu::TextureView,
		light: crate::Light,
		hdr: bool,
		mut profiler: Option<&mut GpuTimestampProfiler>,
	) {
		self.hdr_scene = hdr.then(|| output.clone());
		let eye = frame.views[0];
		let mirror = frame.views.get(1).copied().unwrap_or(eye);
		let key = self.targets.as_ref().expect("prepared").key;

		let simulated = self
			.targets
			.as_ref()
			.is_some_and(|t| t.surface.sim.is_some());
		let params = self.params(eye, mirror, light, simulated);
		self.tracked = 0;
		let triangles = if simulated {
			self.spray.len() as u32 * SPLASH_TRIANGLES + self.drips.len() as u32
		} else {
			0
		};
		let targets = self.targets.as_mut().expect("prepared water targets");

		gpu.queue()
			.write_buffer(&targets.surface.uniform, 0, bytemuck::bytes_of(&params));
		let unseen = Params {
			inverse: Mat4::ZERO,
			projection: Mat4::ZERO,
			mirror: Mat4::ZERO,
			..params
		};
		let last = targets.last.replace(unseen);
		self.is_new = last.is_none_or(|last| last != unseen);
		let mut state = 0;

		match (&mut self.field, &mut targets.surface.sim) {
			(Some(field), Some(sim)) => {
				sim.update(gpu, encoder, field, profiler.as_deref_mut());
				state = sim.index;
			}
			(Some(field), None) => {
				field.pending.clear();
				self.spray.clear();
				self.drips.clear();
			}
			_ => {}
		}

		// A blank mirror pixel must stay transparent. An opaque sky there
		// would hide the banks and put a second sun in the reflection.
		let reflected = FramePass {
			sky: None,
			background: None,
			clear: wgpu::Color::TRANSPARENT,
			..*frame
		};

		if let (Some(depth_first), true) = (frame.depth_first, frame.views.len() > 1) {
			depth_first.record(
				encoder,
				&reflected,
				1,
				instances,
				morphs,
				&targets.reflection.attachments.depth,
				profiler
					.as_deref_mut()
					.and_then(|p| p.render_pass_timestamps("reflection_depth_first")),
			);
		}

		for (index, name, pass) in [
			(0, "scene_main", &targets.scene),
			(1, "water_reflection", &targets.reflection),
		] {
			if index >= frame.views.len() {
				break;
			}

			record_pass_inner(
				&pass.attachments,
				instances,
				shadows,
				morphs,
				encoder,
				&pass.color,
				index..index + 1,
				if index == 0 { frame } else { &reflected },
				profiler
					.as_deref_mut()
					.and_then(|p| p.render_pass_timestamps(name)),
			);
		}
		let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
			label: Some("water surface"),
			color_attachments: &[Some(wgpu::RenderPassColorAttachment {
				view: output,
				depth_slice: None,
				resolve_target: None,
				ops: wgpu::Operations {
					load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
					store: wgpu::StoreOp::Store,
				},
			})],
			timestamp_writes: profiler.and_then(|p| p.render_pass_timestamps("water_surface")),
			..Default::default()
		});
		// Switching shadows must not discard the interaction history.
		let sun = frame.sun_layout;
		let banks = self
			.surroundings
			.as_ref()
			.filter(|_| key.3.is_some())
			.and_then(|s| s.ready(gpu));
		let strip = banks.as_ref().map(|strip| &strip.layout);
		pass.set_pipeline(targets.surface.pipeline(gpu, sun, strip, frame.smooths));

		if let Some(strip) = &banks {
			pass.set_bind_group(2, &strip.group, &[]);
		}

		if sun.is_some() {
			pass.set_bind_group(3, frame.forward_plus, &[]);
		}

		let bindings = targets.bindings[usize::from(frame.clouds.is_some())].get_or_init(|| {
			let sky = match frame.clouds {
				Some(clouds) => clouds,
				None => self.sky.on(gpu),
			};

			targets.bind_inputs(gpu, sky)
		});
		pass.set_bind_group(0, &bindings[state], &[]);
		pass.set_bind_group(1, frame.globals, &[0]);
		pass.draw(0..3 * (1 + triangles), 0..1);
	}

	fn smoothed(&mut self, picture: &wgpu::TextureView) {
		self.hdr_scene = Some(picture.clone());
	}

	fn depth(&self) -> Option<&wgpu::TextureView> {
		let targets = self.targets.as_ref()?;
		Some(&targets.scene.attachments.depth)
	}
}

/// The view and projection that see what water at `level` reflects to `eye`.
pub(crate) fn mirrored(eye: &ViewParams, level: f32) -> (Mat4, Mat4) {
	// Reflect in Y, then flip camera X to keep the original winding.
	let reflect =
		Mat4::from_translation(Vec3::Y * (2. * level)) * Mat4::from_scale(Vec3::new(1., -1., 1.));
	let view = Mat4::from_scale(Vec3::new(-1., 1., 1.)) * eye.view * reflect;
	// Oblique near plane for WebGPU's 0..w clip space. The bed must
	// never obscure a post seen from the virtual camera under the water.
	let plane = view.inverse().transpose() * Vec4::new(0., 1., 0., -level);
	let corner = eye.projection.inverse() * Vec4::new(plane.x.signum(), plane.y.signum(), 1., 1.);
	let mut rows = eye.projection.transpose();
	rows.z_axis = plane / plane.dot(corner).max(0.00001);
	(view, rows.transpose())
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, bytemuck::Zeroable, bytemuck::Pod)]
struct Params {
	inverse: Mat4,
	projection: Mat4,
	mirror: Mat4,
	eye: Vec4,
	sun: Vec4,
	sunlight: Vec4,
	absorption: Vec4,
	scatter: Vec4,
	gust: Vec4,
	breeze: Vec4,
	flecks: Vec4,
	sediment: Vec4,
	foam: Vec4,
	scum: Vec4,
	bed_tint: Vec4,
	sky_tint: Vec4,
	grazing_tint: Vec4,
	shore: Vec4,
	pools: [Vec4; 16],
	motion: Vec4,
	waves: [Vec4; 3],
	obstacles: [Vec4; 16],
	region: Vec4,
	hulls: [Hull; 8],
	spray: [Impact; SPRAY_LIMIT],
	strokes: [Impact; STROKE_LIMIT],
	wet: [Vec4; 8],
}

type TargetKey = ([u32; 2], [u32; 2], Format, Option<Reflection>);
/// The pictures of one size that the surface is drawn from.
struct Targets {
	key: TargetKey,
	scene: SampledScene,
	reflection: SampledScene,
	/// What the last frame's surface looked like from anywhere.
	last: Option<Params>,
	/// For a panorama and for the scene's sky, each from its first use.
	bindings: [std::sync::OnceLock<[wgpu::BindGroup; 2]>; 2],
	surface: Surface,
}

/// What draws the surface at any size, and the waves on it.
struct Surface {
	/// The [`Gpu::generation`] it is on. Devices themselves can't be told apart:
	/// those of two instances are equal to wgpu.
	generation: u64,
	format: Format,
	/// How it mirrors the scene. `None` is plain water.
	mirrors: Option<Reflection>,
	layout: wgpu::BindGroupLayout,
	/// Without the sun's shadow maps and with them, then the same with
	/// surroundings, and then all four for a picture that is mixed with the ones
	/// before it. Each is made at its first use.
	pipelines: [Option<wgpu::RenderPipeline>; 8],
	/// The lattice that every band of noise is read from.
	noise: Option<(wgpu::TextureView, wgpu::Sampler)>,
	uniform: wgpu::Buffer,
	sampler: wgpu::Sampler,
	comparison: wgpu::Sampler,
	sim: Option<Simulation>,
}

fn bind(
	device: &wgpu::Device,
	layout: &wgpu::BindGroupLayout,
	resources: &[wgpu::BindingResource<'_>],
) -> wgpu::BindGroup {
	let entries: Vec<_> = resources
		.iter()
		.enumerate()
		.map(|(i, r)| wgpu::BindGroupEntry {
			binding: i as u32,
			resource: r.clone(),
		})
		.collect();
	device.create_bind_group(&wgpu::BindGroupDescriptor {
		label: Some("water"),
		layout,
		entries: &entries,
	})
}

// One R8 lattice for all the noise bands. The 512-cell period is also
// used for phase reduction, so wrapping a moving band cannot make it jump.
fn lattice(gpu: &Gpu) -> wgpu::TextureView {
	use wgpu::util::DeviceExt;
	let mut state = 0x60ff_8711u32;
	let texels: Vec<_> = (0..512 * 512)
		.map(|_| {
			state ^= state << 13;
			state ^= state >> 17;
			state ^= state << 5;
			state.to_be_bytes()[0]
		})
		.collect();
	gpu.device()
		.create_texture_with_data(
			gpu.queue(),
			&wgpu::TextureDescriptor {
				label: Some("water noise"),
				size: wgpu::Extent3d {
					width: 512,
					height: 512,
					depth_or_array_layers: 1,
				},
				mip_level_count: 1,
				sample_count: 1,
				dimension: wgpu::TextureDimension::D2,
				format: Format::R8Unorm,
				usage: Usage::TEXTURE_BINDING,
				view_formats: &[],
			},
			wgpu::util::TextureDataOrder::LayerMajor,
			&texels,
		)
		.create_view(&wgpu::TextureViewDescriptor::default())
}

// Unpolarised transmission at the air-water interface (n = 1.333).
fn sun_transmission(cosine: f32) -> f32 {
	let c = cosine.clamp(0., 1.);
	const INDEX: f32 = 1.333;
	let transmitted = (1. - (1. - c * c) / (INDEX * INDEX)).sqrt();
	let s = (c - INDEX * transmitted) / (c + INDEX * transmitted);
	let p = (INDEX * c - transmitted) / (INDEX * c + transmitted);
	1. - f32::midpoint(s * s, p * p)
}

fn surface_layout(device: &wgpu::Device, plain: bool) -> wgpu::BindGroupLayout {
	use crate::gpu::{sampler_entry, texture_entry, uniform_entry};
	use wgpu::{ShaderStages as S, TextureSampleType as T, TextureViewDimension as D};
	let filtered = T::Float { filterable: true };
	let sampled = |n| texture_entry(n, S::FRAGMENT, filtered, D::D2);
	let both = S::VERTEX | S::FRAGMENT;
	let mut entries = vec![
		uniform_entry(0, both, false),
		wgpu::BindGroupLayoutEntry {
			visibility: both,
			..sampler_entry(1)
		},
		sampled(2),
		texture_entry(3, S::FRAGMENT, T::Depth, D::D2),
		texture_entry(5, both, filtered, D::D2),
	];

	if plain {
		entries.push(wgpu::BindGroupLayoutEntry {
			ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
			..sampler_entry(4)
		});
	} else {
		entries.extend([sampled(4), sampled(6), sampled(7), sampler_entry(8)]);
	}

	device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
		label: Some("water inputs"),
		entries: &entries,
	})
}

pub(crate) const LIGHTING: &str = concat!(
	include_str!("../shader/sky.wgsl"),
	include_str!("../shader/globals.wgsl"),
	include_str!("../shader/environment.wgsl"),
	include_str!("../shader/air.wgsl"),
	include_str!("../shader/output.wgsl"),
	include_str!("water/lighting.wgsl"),
);

// Keep the optional groups out of both the bind layout and the shader
// so devices without a strip or a shadow map need no dummy textures.
fn surface_pipeline(
	gpu: &Gpu,
	(format, mirrors): (Format, Option<Reflection>),
	inputs: &wgpu::BindGroupLayout,
	shadows: Option<&wgpu::BindGroupLayout>,
	surroundings: Option<&wgpu::BindGroupLayout>,
	smooths: bool,
) -> wgpu::RenderPipeline {
	let device = gpu.device();
	let groups = [
		Some(inputs),
		Some(&gpu.shared().globals_layout),
		surroundings,
		shadows,
	];
	let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
		label: Some("water"),
		bind_group_layouts: if shadows.is_some() {
			&groups
		} else if surroundings.is_some() {
			&groups[..3]
		} else {
			&groups[..2]
		},
		immediate_size: 0,
	});

	let shadow_source = if shadows.is_some() {
		include_str!("../shader/shadows_cascaded.wgsl")
	} else {
		include_str!("../shader/shadows_none.wgsl")
	};

	let surface = if mirrors.is_some() {
		include_str!("water.wgsl")
	} else {
		include_str!("water/plain.wgsl")
	};

	let local = if surroundings.is_some() {
		include_str!("surroundings.wgsl")
	} else {
		"fn complete_reflection(point:vec3f, ray:vec3f, sky_light:vec3f, live:vec4f) -> vec4f { return live; }"
	};

	let source = [
		include_str!("water/common.wgsl"),
		local,
		shadow_source,
		LIGHTING,
		surface,
	]
	.concat();
	let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
		label: Some("water"),
		source: wgpu::ShaderSource::Wgsl(source.into()),
	});
	let smooths_constant = [("SMOOTHS", f64::from(u8::from(smooths)))];
	let constants = if mirrors.is_some() {
		&smooths_constant[..]
	} else {
		&[]
	};
	let blend = if smooths {
		wgpu::BlendState {
			alpha: wgpu::BlendComponent::REPLACE,
			..wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING
		}
	} else {
		wgpu::BlendState::ALPHA_BLENDING
	};
	device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
		label: Some("water"),
		layout: Some(&layout),
		vertex: wgpu::VertexState {
			module: &shader,
			entry_point: Some("vs"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			buffers: &[],
		},
		primitive: wgpu::PrimitiveState::default(),
		depth_stencil: None,
		multisample: wgpu::MultisampleState::default(),
		fragment: Some(wgpu::FragmentState {
			module: &shader,
			entry_point: Some(if mirrors == Some(Reflection::ScreenSpace) {
				"fs_screen"
			} else {
				"fs"
			}),
			compilation_options: wgpu::PipelineCompilationOptions {
				constants,
				..Default::default()
			},
			targets: &[Some(wgpu::ColorTargetState {
				format,
				blend: mirrors.is_some().then_some(blend),
				write_mask: wgpu::ColorWrites::ALL,
			})],
		}),
		multiview_mask: None,
		cache: None,
	})
}

impl Surface {
	/// Whether this can draw what `key` asks for on `gpu`.
	fn suits(&self, gpu: &Gpu, key: TargetKey) -> bool {
		self.generation == gpu.generation() && (self.format, self.mirrors) == (key.2, key.3)
	}

	/// The pipeline for a scene whose shadow maps are laid out as `sun` and its
	/// surroundings as `strip`, where it has any. If the picture is mixed with the
	/// ones before it, `smooths`, its alpha says how much of them each pixel takes.
	fn pipeline(
		&mut self,
		gpu: &Gpu,
		sun: Option<&wgpu::BindGroupLayout>,
		strip: Option<&wgpu::BindGroupLayout>,
		smooths: bool,
	) -> &wgpu::RenderPipeline {
		let kind = (self.format, self.mirrors);
		let index = usize::from(sun.is_some())
			+ 2 * usize::from(strip.is_some())
			+ 4 * usize::from(smooths);
		self.pipelines[index]
			.get_or_insert_with(|| surface_pipeline(gpu, kind, &self.layout, sun, strip, smooths))
	}

	fn new(gpu: &Gpu, key: TargetKey, field: Option<&Field>) -> Self {
		let device = gpu.device();
		let uniform = device.create_buffer(&wgpu::BufferDescriptor {
			label: Some("water parameters"),
			size: size_of::<Params>() as u64,
			usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
			mapped_at_creation: false,
		});
		let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
			mag_filter: wgpu::FilterMode::Linear,
			min_filter: wgpu::FilterMode::Linear,
			..Default::default()
		});
		let sim = field.map(|f| Simulation::new(gpu, f, &uniform));

		let comparison = device.create_sampler(&wgpu::SamplerDescriptor {
			compare: Some(wgpu::CompareFunction::LessEqual),
			..Default::default()
		});
		let noise = key.3.map(|_| {
			let repeat = device.create_sampler(&wgpu::SamplerDescriptor {
				address_mode_u: wgpu::AddressMode::Repeat,
				address_mode_v: wgpu::AddressMode::Repeat,
				mag_filter: wgpu::FilterMode::Linear,
				min_filter: wgpu::FilterMode::Linear,
				..Default::default()
			});
			(lattice(gpu), repeat)
		});

		Self {
			generation: gpu.generation(),
			format: key.2,
			mirrors: key.3,
			layout: surface_layout(device, key.3.is_none()),
			pipelines: [const { None }; 8],
			noise,
			uniform,
			sampler,
			comparison,
			sim,
		}
	}
}

impl Targets {
	fn new(gpu: &Gpu, key: TargetKey, surface: Surface) -> Self {
		Self {
			key,
			scene: SampledScene::new(gpu, key.0, key.2, true),
			reflection: SampledScene::new(gpu, key.1, key.2, false),
			last: None,
			bindings: Default::default(),
			surface,
		}
	}

	/// What the surface reads, with `sky` above it, for each state of the waves.
	fn bind_inputs(&self, gpu: &Gpu, sky: &wgpu::TextureView) -> [wgpu::BindGroup; 2] {
		use wgpu::BindingResource::{Sampler, TextureView};

		let device = gpu.device();
		let (scene, reflection) = (&self.scene, &self.reflection);
		let Surface {
			layout,
			noise,
			uniform,
			sampler,
			comparison,
			sim,
			..
		} = &self.surface;
		std::array::from_fn(|i| {
			let Some((noise, repeat)) = noise else {
				return bind(
					device,
					layout,
					&[
						uniform.as_entire_binding(),
						Sampler(sampler),
						TextureView(&scene.color),
						TextureView(&scene.attachments.depth),
						Sampler(comparison),
						TextureView(sky),
					],
				);
			};

			bind(
				device,
				layout,
				&[
					uniform.as_entire_binding(),
					Sampler(sampler),
					TextureView(&scene.color),
					TextureView(&scene.attachments.depth),
					TextureView(&reflection.color),
					TextureView(sky),
					TextureView(sim.as_ref().map_or(&reflection.color, |s| &s.states[i])),
					TextureView(noise),
					Sampler(repeat),
				],
			)
		})
	}
}
