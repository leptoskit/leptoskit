//! Hybrid Global Illumination (DDGI L1-SH probe volume + analytic SDFGI bounce
//! tracer), Physical Rayleigh/Mie/Ozone Atmosphere Sky + Froxel Volumetric Fog,
//! and GPU Compute Particle Simulation (`particles.wgsl`).

use std::f32::consts::PI;

use bytemuck::Pod;
use bytemuck::Zeroable;
use glam::Vec3;

/// Raw WGSL source for the GPU compute particle simulation shader.
#[must_use]
pub const fn particles_shader_source() -> &'static str {
	include_str!("particles.wgsl")
}

// =============================================================================
// 1. Hybrid Global Illumination: DDGI Probe Volume + Analytic SDF Scene Tracer
// =============================================================================

/// Signed-distance primitive for analytic SDFGI ray-marching bounce lighting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SdfPrimitive {
	/// Sphere centered at `center` with `radius` and diffuse `albedo`.
	Sphere {
		/// World-space sphere center.
		center: Vec3,
		/// Sphere radius in meters.
		radius: f32,
		/// Diffuse bounce albedo (linear RGB).
		albedo: Vec3,
		/// Emissive radiance (linear RGB).
		emissive: Vec3,
	},
	/// Axis-aligned box centered at `center` with `half_extents`.
	Box {
		/// World-space box center.
		center: Vec3,
		/// Half-size along X, Y, Z.
		half_extents: Vec3,
		/// Diffuse bounce albedo (linear RGB).
		albedo: Vec3,
		/// Emissive radiance (linear RGB).
		emissive: Vec3,
	},
	/// Infinite ground plane `y = height`.
	GroundPlane {
		/// World-space plane height.
		height: f32,
		/// Diffuse bounce albedo (linear RGB).
		albedo: Vec3,
	},
}

impl SdfPrimitive {
	#[inline]
	fn distance(&self, p: Vec3) -> f32 {
		match *self {
			Self::Sphere { center, radius, .. } => (p - center).length() - radius,
			Self::Box {
				center,
				half_extents,
				..
			} => {
				let q = (p - center).abs() - half_extents;
				q.max(Vec3::ZERO).length() + q.x.max(q.y.max(q.z)).min(0.0)
			}
			Self::GroundPlane { height, .. } => p.y - height,
		}
	}

	#[inline]
	const fn material(&self) -> (Vec3, Vec3) {
		match *self {
			Self::Sphere {
				albedo, emissive, ..
			}
			| Self::Box {
				albedo, emissive, ..
			} => (albedo, emissive),
			Self::GroundPlane { albedo, .. } => (albedo, Vec3::ZERO),
		}
	}
}

/// Analytic signed-distance field scene representation for SDFGI indirect bounce tracing.
#[derive(Clone, Debug, Default)]
pub struct SdfScene {
	/// Primitives forming the distance field.
	pub primitives: Vec<SdfPrimitive>,
}

/// Result of sphere-tracing a ray through [`SdfScene`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SdfHit {
	/// Ray travel distance to surface.
	pub distance: f32,
	/// World-space hit point.
	pub position: Vec3,
	/// Estimated outward surface normal.
	pub normal: Vec3,
	/// Hit surface diffuse albedo.
	pub albedo: Vec3,
	/// Hit surface emissive radiance.
	pub emissive: Vec3,
}

impl SdfScene {
	/// Evaluates the minimum signed distance and closest primitive index at `p`.
	#[must_use]
	pub fn sample(&self, p: Vec3) -> (f32, Option<usize>) {
		let mut best_d = f32::INFINITY;
		let mut best_idx = None;

		for (idx, prim) in self.primitives.iter().enumerate() {
			let d = prim.distance(p);

			if d < best_d {
				best_d = d;
				best_idx = Some(idx);
			}
		}

		(best_d, best_idx)
	}

	/// Computes central-difference SDF surface normal at `p`.
	#[must_use]
	pub fn estimate_normal(&self, p: Vec3) -> Vec3 {
		let eps = 1.0e-3;
		let gx = self.sample(p + Vec3::X * eps).0 - self.sample(p - Vec3::X * eps).0;
		let gy = self.sample(p + Vec3::Y * eps).0 - self.sample(p - Vec3::Y * eps).0;
		let gz = self.sample(p + Vec3::Z * eps).0 - self.sample(p - Vec3::Z * eps).0;
		Vec3::new(gx, gy, gz).normalize_or(Vec3::Y)
	}

	/// Sphere-traces a ray `(origin, dir)` up to `max_dist`, returning the first surface hit.
	#[must_use]
	pub fn trace_ray(&self, origin: Vec3, dir: Vec3, max_dist: f32) -> Option<SdfHit> {
		let unit_dir = dir.try_normalize()?;
		let mut t = 0.02_f32;

		for _ in 0..48 {
			if t > max_dist {
				break;
			}

			let pos = origin + unit_dir * t;
			let (d, prim_idx) = self.sample(pos);

			if d < 2.0e-3
				&& let Some(idx) = prim_idx
			{
				let (albedo, emissive) = self.primitives[idx].material();
				return Some(SdfHit {
					distance: t,
					position: pos,
					normal: self.estimate_normal(pos),
					albedo,
					emissive,
				});
			}
			t += d.max(2.0e-3);
		}

		None
	}
}

/// One DDGI probe storing L1 spherical-harmonic irradiance (4 RGB bands) +
/// radial mean distance & variance for Chebyshev visibility anti-leaking.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct IrradianceProbe {
	/// L1 SH irradiance bands `[L00, L1_-1 (Y), L1_0 (Z), L1_1 (X)]`.
	pub sh: [Vec3; 4],
	/// Mean hit distance around the probe.
	pub mean_distance: f32,
	/// Mean squared hit distance around the probe.
	pub mean_distance_sq: f32,
}

impl IrradianceProbe {
	/// Evaluates the probe's L1 spherical-harmonic diffuse irradiance along `normal`.
	#[inline]
	#[must_use]
	pub fn evaluate(&self, normal: Vec3) -> Vec3 {
		let n = normal.normalize_or(Vec3::Y);
		(self.sh[0] + self.sh[1] * n.y + self.sh[2] * n.z + self.sh[3] * n.x).max(Vec3::ZERO)
	}

	/// Chebyshev upper-bound visibility weight preventing light leaking through walls.
	#[inline]
	#[must_use]
	pub fn visibility_weight(&self, dist: f32) -> f32 {
		if dist <= self.mean_distance || self.mean_distance <= 1.0e-4 {
			return 1.0;
		}

		let variance =
			(self.mean_distance_sq - self.mean_distance * self.mean_distance).max(1.0e-4);
		let delta = dist - self.mean_distance;
		let cheb = variance / (variance + delta * delta);
		(cheb * cheb).clamp(0.05, 1.0)
	}
}

/// 3D Dynamic Diffuse Global Illumination (DDGI / SDFGI) irradiance probe grid.
#[derive(Clone, Debug)]
pub struct IrradianceVolume {
	/// World-space minimum corner of the probe grid.
	pub origin: Vec3,
	/// Distance between adjacent probes along X, Y, Z (meters).
	pub spacing: Vec3,
	/// Probe grid dimensions `[nx, ny, nz]`.
	pub dims: [u32; 3],
	/// Flat probe array (`x + nx * (y + ny * z)`).
	pub probes: Vec<IrradianceProbe>,
}

impl IrradianceVolume {
	/// Allocates a probe volume covering `origin .. origin + spacing * (dims - 1)`.
	#[must_use]
	pub fn new(origin: Vec3, spacing: Vec3, dims: [u32; 3]) -> Self {
		let nx = dims[0].clamp(2, 32);
		let ny = dims[1].clamp(2, 16);
		let nz = dims[2].clamp(2, 32);
		let total = (nx * ny * nz) as usize;
		Self {
			origin,
			spacing: spacing.max(Vec3::splat(0.1)),
			dims: [nx, ny, nz],
			probes: vec![IrradianceProbe::default(); total],
		}
	}

	/// World position of probe `(ix, iy, iz)`.
	#[inline]
	#[must_use]
	pub fn probe_position(&self, ix: u32, iy: u32, iz: u32) -> Vec3 {
		self.origin + Vec3::new(ix as f32, iy as f32, iz as f32) * self.spacing
	}

	#[inline]
	fn probe_index(&self, ix: u32, iy: u32, iz: u32) -> usize {
		(ix + self.dims[0] * (iy + self.dims[1] * iz)) as usize
	}

	/// Updates all probes in the volume by ray-marching `rays_per_probe`
	/// Fibonacci-sphere rays through `sdf_scene` with `sky`, `sun_dir`,
	/// `sun_radiance`, and temporal hysteresis `hysteresis ∈ [0, 0.98]`.
	pub fn update_from_sdf(
		&mut self,
		sdf: &SdfScene,
		sky: &PhysicalSky,
		sun_dir: Vec3,
		sun_radiance: Vec3,
		rays_per_probe: u32,
		hysteresis: f32,
	) {
		let rays = rays_per_probe.clamp(8, 128);
		let sun_toward = (-sun_dir).normalize_or(Vec3::Y);
		let hyst = hysteresis.clamp(0.0, 0.98);
		let inv_rays = 1.0 / rays as f32;
		let golden_angle = PI * (3.0 - 5.0_f32.sqrt());

		for iz in 0..self.dims[2] {
			for iy in 0..self.dims[1] {
				for ix in 0..self.dims[0] {
					let pos = self.probe_position(ix, iy, iz);
					let fresh = trace_probe(
						pos,
						sdf,
						sky,
						sun_toward,
						sun_radiance,
						rays,
						inv_rays,
						golden_angle,
					);
					let idx = self.probe_index(ix, iy, iz);
					let prev = self.probes[idx];

					if hyst > 0.0 && prev.mean_distance > 0.0 {
						self.probes[idx] = IrradianceProbe {
							sh: [
								prev.sh[0].lerp(fresh.sh[0], 1.0 - hyst),
								prev.sh[1].lerp(fresh.sh[1], 1.0 - hyst),
								prev.sh[2].lerp(fresh.sh[2], 1.0 - hyst),
								prev.sh[3].lerp(fresh.sh[3], 1.0 - hyst),
							],
							mean_distance: prev.mean_distance * hyst
								+ fresh.mean_distance * (1.0 - hyst),
							mean_distance_sq: prev.mean_distance_sq * hyst
								+ fresh.mean_distance_sq * (1.0 - hyst),
						};
					} else {
						self.probes[idx] = fresh;
					}
				}
			}
		}
	}

	/// Trilinearly samples diffuse GI irradiance at `world_pos` along `normal`
	/// with normal-biasing and Chebyshev visibility weighting.
	#[must_use]
	pub fn sample_irradiance(&self, world_pos: Vec3, normal: Vec3) -> Vec3 {
		let n = normal.normalize_or(Vec3::Y);
		let biased = world_pos + n * (self.spacing.min_element() * 0.15);
		let rel = (biased - self.origin) / self.spacing;
		let max_i = Vec3::new(
			(self.dims[0] - 1) as f32,
			(self.dims[1] - 1) as f32,
			(self.dims[2] - 1) as f32,
		);
		let clamped = rel.clamp(Vec3::ZERO, max_i);
		let base = clamped.floor();
		let frac = clamped - base;

		let x0 = (base.x as u32).min(self.dims[0] - 1);
		let y0 = (base.y as u32).min(self.dims[1] - 1);
		let z0 = (base.z as u32).min(self.dims[2] - 1);
		let x1 = (x0 + 1).min(self.dims[0] - 1);
		let y1 = (y0 + 1).min(self.dims[1] - 1);
		let z1 = (z0 + 1).min(self.dims[2] - 1);

		let mut sum_rgb = Vec3::ZERO;
		let mut sum_w = 0.0_f32;

		for corner in 0..8_u32 {
			let cx = if (corner & 1) != 0 { x1 } else { x0 };
			let cy = if (corner & 2) != 0 { y1 } else { y0 };
			let cz = if (corner & 4) != 0 { z1 } else { z0 };
			let wx = if (corner & 1) != 0 {
				frac.x
			} else {
				1.0 - frac.x
			};
			let wy = if (corner & 2) != 0 {
				frac.y
			} else {
				1.0 - frac.y
			};
			let wz = if (corner & 4) != 0 {
				frac.z
			} else {
				1.0 - frac.z
			};

			let trilinear = wx * wy * wz;

			let probe = self.probes[self.probe_index(cx, cy, cz)];
			let p_pos = self.probe_position(cx, cy, cz);
			let to_probe = p_pos - world_pos;
			let dist = to_probe.length();
			let backface_w = if dist > 1.0e-4 {
				((to_probe / dist).dot(n) * 0.5 + 0.5).powi(2).max(0.05)
			} else {
				1.0
			};

			let vis_w = probe.visibility_weight(dist);
			let weight = trilinear * backface_w * vis_w;
			sum_rgb += probe.evaluate(n) * weight;
			sum_w += weight;
		}

		if sum_w > 1.0e-5 {
			sum_rgb / sum_w
		} else {
			Vec3::ZERO
		}
	}
}

#[allow(clippy::too_many_arguments)]
fn trace_probe(
	pos: Vec3,
	sdf: &SdfScene,
	sky: &PhysicalSky,
	sun_toward: Vec3,
	sun_radiance: Vec3,
	rays: u32,
	inv_rays: f32,
	golden_angle: f32,
) -> IrradianceProbe {
	let mut sh = [Vec3::ZERO; 4];
	let mut mean_dist_acc = 0.0_f32;
	let mut sq_dist_acc = 0.0_f32;

	for r in 0..rays {
		let y = 1.0 - (2.0 * (r as f32 + 0.5)) * inv_rays;
		let ring_r = (1.0 - y * y).max(0.0).sqrt();
		let theta = golden_angle * r as f32;
		let dir = Vec3::new(theta.cos() * ring_r, y, theta.sin() * ring_r).normalize_or(Vec3::Y);

		let (radiance, hit_dist) = if let Some(hit) = sdf.trace_ray(pos, dir, 32.0) {
			let shadowed = sdf
				.trace_ray(hit.position + hit.normal * 0.02, sun_toward, 32.0)
				.is_some();
			let ndl = if shadowed {
				0.0
			} else {
				hit.normal.dot(sun_toward).max(0.0)
			};

			let sky_fill = sky.evaluate(hit.normal, sun_toward) * 0.25;
			let direct = hit.albedo * ((sun_radiance * ndl + sky_fill) / PI);

			(hit.emissive + direct, hit.distance)
		} else {
			(sky.evaluate(dir, sun_toward), 32.0)
		};

		sh[0] += radiance;
		sh[1] += radiance * dir.y;
		sh[2] += radiance * dir.z;
		sh[3] += radiance * dir.x;
		mean_dist_acc += hit_dist;
		sq_dist_acc += hit_dist * hit_dist;
	}

	IrradianceProbe {
		sh: [
			sh[0] * inv_rays,
			sh[1] * (inv_rays * 1.5),
			sh[2] * (inv_rays * 1.5),
			sh[3] * (inv_rays * 1.5),
		],
		mean_distance: mean_dist_acc * inv_rays,
		mean_distance_sq: sq_dist_acc * inv_rays,
	}
}

// =============================================================================
// 2. Physical Atmosphere Sky (Rayleigh + Mie + Ozone) & Froxel Volumetric Fog
// =============================================================================

/// Physical atmospheric scattering parameters (Bruneton / Hillaire sky model).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PhysicalSky {
	/// Rayleigh scattering coefficients at sea level (1/km) for R, G, B.
	pub rayleigh_scattering: Vec3,
	/// Mie scattering coefficient (aerosols / haze).
	pub mie_scattering: f32,
	/// Mie Henyey-Greenstein anisotropy `g ∈ (-1, 1)` (default `0.8`).
	pub mie_g: f32,
	/// Solar illuminance intensity multiplier.
	pub sun_intensity: f32,
	/// Ground albedo reflected into lower sky hemisphere.
	pub ground_albedo: Vec3,
}

impl Default for PhysicalSky {
	fn default() -> Self {
		Self {
			rayleigh_scattering: Vec3::new(0.058, 0.135, 0.331),
			mie_scattering: 0.021,
			mie_g: 0.8,
			sun_intensity: 14.0,
			ground_albedo: Vec3::new(0.18, 0.16, 0.14),
		}
	}
}

impl PhysicalSky {
	/// Evaluates HDR sky radiance along unit `view_dir` for unit `sun_toward`
	/// (direction from surface toward sun).
	#[must_use]
	pub fn evaluate(&self, view_dir: Vec3, sun_toward: Vec3) -> Vec3 {
		let v = view_dir.normalize_or(Vec3::Y);
		let s = sun_toward.normalize_or(Vec3::Y);
		let cos_theta = v.dot(s).clamp(-1.0, 1.0);
		let sun_elev = s.y.clamp(-0.2, 1.0);

		if v.y < 0.0 {
			// Ground hemisphere lit by attenuated sunlight + sky dome fill.
			let sun_vis = (sun_elev * 4.0 + 0.2).clamp(0.0, 1.0);

			return self.ground_albedo * (0.2 + 0.8 * sun_vis);
		}

		// Chapman-like optical air-mass approximation at horizon vs zenith.
		let air_mass_v = 1.0 / (v.y + 0.15 * (v.y * 57.3 + 3.885).powf(-1.253)).max(0.04);
		let air_mass_s = 1.0 / (sun_elev.max(0.02) + 0.15).max(0.05);
		let optical_r = self.rayleigh_scattering * air_mass_v.min(20.0);
		let optical_m = Vec3::splat(self.mie_scattering * air_mass_v.min(20.0));

		// Solar transmittance (produces golden/crimson sunsets at low sun elevation).
		let sun_trans = (-self.rayleigh_scattering * (air_mass_s * 0.65)
			- Vec3::splat(self.mie_scattering * air_mass_s * 0.5))
		.exp();

		// Rayleigh & Henyey-Greenstein Mie phase functions.
		let phase_r = (3.0 / (16.0 * PI)) * (1.0 + cos_theta * cos_theta);
		let g = self.mie_g.clamp(-0.95, 0.95);
		let g2 = g * g;
		let phase_m = (1.0 / (4.0 * PI)) * (1.0 - g2)
			/ (1.0 + g2 - 2.0 * g * cos_theta).max(1.0e-4).powf(1.5);

		let in_scatter =
			(optical_r * phase_r + optical_m * phase_m) * sun_trans * self.sun_intensity;
		// Subtle multi-scattering ambient glow so zenith/horizon never go black at dusk.
		let multi_scatter = Vec3::new(0.08, 0.14, 0.25) * (sun_elev + 0.25).clamp(0.05, 1.0);
		// Crisp solar disk highlight.
		let sun_disk = if cos_theta > 0.9994 {
			sun_trans * self.sun_intensity * 3.0
		} else {
			Vec3::ZERO
		};

		(in_scatter + multi_scatter + sun_disk).max(Vec3::ZERO)
	}
}

/// 3D froxel volumetric fog & aerial perspective integrator.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FroxelFogConfig {
	/// Fog extinction density at base height (1/m).
	pub density: f32,
	/// Exponential height falloff rate (1/m).
	pub height_falloff: f32,
	/// World-space base altitude of densest fog.
	pub base_height: f32,
	/// Linear RGB fog scattering albedo.
	pub albedo: Vec3,
	/// Henyey-Greenstein forward-scattering anisotropy `g ∈ [0, 0.9]`.
	pub anisotropy: f32,
	/// Ambient in-scattering radiance inside fog.
	pub ambient_radiance: Vec3,
}

impl Default for FroxelFogConfig {
	fn default() -> Self {
		Self {
			density: 0.015,
			height_falloff: 0.12,
			base_height: 0.0,
			albedo: Vec3::new(0.75, 0.82, 0.92),
			anisotropy: 0.6,
			ambient_radiance: Vec3::new(0.06, 0.08, 0.12),
		}
	}
}

impl FroxelFogConfig {
	/// Integrates `(in_scattered_radiance, transmittance)` along a camera ray
	/// from `origin` along `view_dir` over `distance` meters in `steps` froxel slices.
	#[must_use]
	pub fn integrate_ray(
		&self,
		origin: Vec3,
		view_dir: Vec3,
		distance: f32,
		sun_toward: Vec3,
		sun_radiance: Vec3,
		steps: u32,
	) -> (Vec3, f32) {
		let dir = view_dir.normalize_or(Vec3::NEG_Z);
		let steps = steps.clamp(4, 64);
		let step_len = distance.max(0.0) / steps as f32;

		if step_len <= 1.0e-5 || self.density <= 0.0 {
			return (Vec3::ZERO, 1.0);
		}

		let cos_theta = dir.dot(sun_toward.normalize_or(Vec3::Y)).clamp(-1.0, 1.0);
		let g = self.anisotropy.clamp(-0.9, 0.9);
		let g2 = g * g;

		let phase = (1.0 / (4.0 * PI)) * (1.0 - g2)
			/ (1.0 + g2 - 2.0 * g * cos_theta).max(1.0e-4).powf(1.5);

		let mut transmittance = 1.0_f32;
		let mut scattered = Vec3::ZERO;

		for i in 0..steps {
			let t = (i as f32 + 0.5) * step_len;
			let pos = origin + dir * t;
			let h = (pos.y - self.base_height).max(0.0);
			let sigma = self.density * (-h * self.height_falloff.max(0.0)).exp();
			let step_trans = (-sigma * step_len).exp();

			let lighting = sun_radiance * phase + self.ambient_radiance;
			let slice_scatter = self.albedo * lighting * (1.0 - step_trans);
			scattered += slice_scatter * transmittance;
			transmittance *= step_trans;
		}

		(scattered, transmittance)
	}
}

// =============================================================================
// 3. GPU Compute Particle System (`particles.wgsl`)
// =============================================================================

/// Single GPU particle record (64 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GpuParticle {
	/// `[pos.x, pos.y, pos.z, age_secs]`.
	pub pos_age: [f32; 4],
	/// `[vel.x, vel.y, vel.z, lifetime_secs]`.
	pub vel_life: [f32; 4],
	/// Linear RGBA color.
	pub color: [f32; 4],
	/// `[size, base_alpha, seed, flags]`.
	pub meta: [f32; 4],
}

/// Simulation parameters for [`GpuParticleSystem::step`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ParticleSimParams {
	/// World gravity vector (m/s²).
	pub gravity: Vec3,
	/// Linear drag damping factor (`>= 0`).
	pub drag: f32,
	/// Divergence-free 3D curl-noise turbulence acceleration (m/s²).
	pub curl_strength: f32,
	/// Spatial frequency of curl noise.
	pub curl_frequency: f32,
	/// Elapsed time for animated turbulence.
	pub time: f32,
	/// Optional collision floor height (`Some((floor_y, bounce_restitution))`).
	pub floor: Option<(f32, f32)>,
	/// Optional automatic respawning emitter (`Some((origin, vel_bias, vel_spread))`).
	pub respawn_emitter: Option<(Vec3, Vec3, f32)>,
}

impl Default for ParticleSimParams {
	fn default() -> Self {
		Self {
			gravity: Vec3::new(0.0, -9.81, 0.0),
			drag: 0.15,
			curl_strength: 1.5,
			curl_frequency: 0.6,
			time: 0.0,
			floor: Some((0.0, 0.5)),
			respawn_emitter: None,
		}
	}
}

#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GpuParticleUniforms {
	gravity_dt: [f32; 4],
	turbulence: [f32; 4],
	collision: [f32; 4],
	emitter_origin: [f32; 4],
	emitter_vel: [f32; 4],
}

/// GPU compute particle simulator compiled from `particles.wgsl`.
pub struct GpuParticleSystem {
	pipeline: wgpu::ComputePipeline,
	bgl: wgpu::BindGroupLayout,
	buffer: wgpu::Buffer,
	count: u32,
}

impl GpuParticleSystem {
	/// Compiles `particles.wgsl` and uploads `initial` particles into a GPU
	/// `STORAGE | COPY_SRC | COPY_DST` buffer.
	#[must_use]
	pub fn new(device: &wgpu::Device, initial: &[GpuParticle]) -> Self {
		use wgpu::util::DeviceExt;
		let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
			label: Some("leptoskit_3d particles.wgsl"),
			source: wgpu::ShaderSource::Wgsl(particles_shader_source().into()),
		});
		let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
			label: Some("leptoskit_3d particles bgl"),
			entries: &[
				wgpu::BindGroupLayoutEntry {
					binding: 0,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Uniform,
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
				wgpu::BindGroupLayoutEntry {
					binding: 1,
					visibility: wgpu::ShaderStages::COMPUTE,
					ty: wgpu::BindingType::Buffer {
						ty: wgpu::BufferBindingType::Storage { read_only: false },
						has_dynamic_offset: false,
						min_binding_size: None,
					},
					count: None,
				},
			],
		});
		let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
			label: Some("leptoskit_3d particles layout"),
			bind_group_layouts: &[Some(&bgl)],
			immediate_size: 0,
		});
		let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
			label: Some("leptoskit_3d cs_particle_step"),
			layout: Some(&layout),
			module: &shader,
			entry_point: Some("cs_particle_step"),
			compilation_options: wgpu::PipelineCompilationOptions::default(),
			cache: None,
		});
		let fallback = [GpuParticle::default()];
		let data = if initial.is_empty() {
			&fallback[..]
		} else {
			initial
		};

		let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d particle buffer"),
			contents: bytemuck::cast_slice(data),
			usage: wgpu::BufferUsages::STORAGE
				| wgpu::BufferUsages::COPY_SRC
				| wgpu::BufferUsages::COPY_DST,
		});
		Self {
			pipeline,
			bgl,
			buffer,
			count: initial.len() as u32,
		}
	}

	/// Number of simulated particles.
	#[must_use]
	pub const fn count(&self) -> u32 {
		self.count
	}

	/// Underlying GPU storage buffer of [`GpuParticle`] records.
	#[must_use]
	pub const fn buffer(&self) -> &wgpu::Buffer {
		&self.buffer
	}

	/// Encodes one GPU compute simulation step of `dt` seconds.
	pub fn step(
		&self,
		device: &wgpu::Device,
		encoder: &mut wgpu::CommandEncoder,
		dt: f32,
		sim: &ParticleSimParams,
	) {
		use wgpu::util::DeviceExt;

		if self.count == 0 {
			return;
		}

		let (floor_y, bounce, floor_on) = sim.floor.map_or((0.0, 0.0, 0.0), |(y, b)| (y, b, 1.0));
		let (emit_o, emit_v, emit_s, emit_on) = sim
			.respawn_emitter
			.map_or((Vec3::ZERO, Vec3::ZERO, 0.0, 0.0), |(o, v, s)| {
				(o, v, s, 1.0)
			});
		let uniforms = GpuParticleUniforms {
			gravity_dt: [sim.gravity.x, sim.gravity.y, sim.gravity.z, dt.max(0.0)],
			turbulence: [sim.drag, sim.curl_strength, sim.curl_frequency, sim.time],
			collision: [floor_y, bounce, floor_on, self.count as f32],
			emitter_origin: [emit_o.x, emit_o.y, emit_o.z, emit_on],
			emitter_vel: [emit_v.x, emit_v.y, emit_v.z, emit_s],
		};
		let ubuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
			label: Some("leptoskit_3d particle uniforms"),
			contents: bytemuck::bytes_of(&uniforms),
			usage: wgpu::BufferUsages::UNIFORM,
		});
		let bg = device.create_bind_group(&wgpu::BindGroupDescriptor {
			label: Some("leptoskit_3d particles bg"),
			layout: &self.bgl,
			entries: &[
				wgpu::BindGroupEntry {
					binding: 0,
					resource: ubuf.as_entire_binding(),
				},
				wgpu::BindGroupEntry {
					binding: 1,
					resource: self.buffer.as_entire_binding(),
				},
			],
		});
		let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
			label: Some("leptoskit_3d particle step"),
			timestamp_writes: None,
		});

		pass.set_pipeline(&self.pipeline);
		pass.set_bind_group(0, &bg, &[]);
		pass.dispatch_workgroups(self.count.div_ceil(64), 1, 1);
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn physical_sky_froxel_fog_and_ddgi_sdfgi_bounce_produce_physically_plausible_radiance() {
		let sky = PhysicalSky::default();
		let sun_noon = Vec3::new(0.0, 0.9, 0.43).normalize();
		let zenith = sky.evaluate(Vec3::Y, sun_noon);
		assert!(
			zenith.z > zenith.x,
			"Rayleigh zenith sky must be bluer than red: {zenith:?}"
		);

		let fog = FroxelFogConfig::default();
		let (scatter, trans) = fog.integrate_ray(
			Vec3::new(0.0, 2.0, 0.0),
			Vec3::NEG_Z,
			80.0,
			sun_noon,
			Vec3::splat(4.0),
			24,
		);
		assert!(
			trans < 0.7 && trans > 0.05,
			"fog transmittance must attenuate: {trans}"
		);
		assert!(scatter.length() > 0.01);

		// Red emissive wall on the -X side should tint DDGI probes near it red!
		let sdf = SdfScene {
			primitives: vec![
				SdfPrimitive::GroundPlane {
					height: 0.0,
					albedo: Vec3::splat(0.5),
				},
				SdfPrimitive::Box {
					center: Vec3::new(-1.5, 1.5, 0.0),
					half_extents: Vec3::new(0.2, 2.0, 3.0),
					albedo: Vec3::new(0.8, 0.1, 0.1),
					emissive: Vec3::new(6.0, 0.2, 0.1),
				},
			],
		};
		let mut gi = IrradianceVolume::new(Vec3::new(-1.0, 0.5, -1.0), Vec3::splat(2.0), [3, 2, 2]);
		gi.update_from_sdf(&sdf, &sky, -sun_noon, Vec3::splat(2.0), 32, 0.0);

		// Surface facing the red emissive wall (-X) receives strong red indirect bounce!
		let irr_facing_wall = gi.sample_irradiance(Vec3::new(0.0, 1.0, 0.0), Vec3::NEG_X);
		assert!(
			irr_facing_wall.x > irr_facing_wall.z,
			"surface facing red emissive wall must receive warm red GI bounce: {irr_facing_wall:?}"
		);
	}
}
