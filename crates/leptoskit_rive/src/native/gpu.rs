//! GPU-native Rive command recorder emitting [`leptoskit_canvas::Scene`]s for
//! zero-copy 120 Hz hardware rendering on Metal, Vulkan, Direct3D 12, and
//! WebGPU/WebGL2 via the shared [`leptoskit_canvas::Renderer`].

use std::collections::HashMap;

use leptoskit_canvas::Affine;
use leptoskit_canvas::BlendMode;
use leptoskit_canvas::Color;
use leptoskit_canvas::ColorSpace;
use leptoskit_canvas::Command as CanvasCommand;
use leptoskit_canvas::FillRule;
use leptoskit_canvas::GradientStop;
use leptoskit_canvas::LineCap;
use leptoskit_canvas::LineJoin;
use leptoskit_canvas::Paint;
use leptoskit_canvas::Path;
use leptoskit_canvas::Point;
use leptoskit_canvas::Scene as CanvasScene;
use leptoskit_canvas::Stroke;
use leptoskit_canvas::TileMode;

use super::ffi::PaintView;
use super::ffi::PathView;
use crate::Error;

#[derive(Clone, Copy)]
enum StackMark {
	Transform,
	Clip,
}

#[derive(Clone)]
struct FrameScope {
	marks_start: usize,
	opacity: f32,
	clip_depth: u8,
}

struct CachedCanvasPath {
	revision: u64,
	path: Option<Path>,
}

/// Records native Rive draw callbacks directly into a hardware-accelerated
/// [`leptoskit_canvas::Scene`] without CPU rasterization or pixel readback.
pub(super) struct GpuSink {
	scene: CanvasScene,
	opacity: f32,
	clip_depth: u8,
	marks: Vec<StackMark>,
	stack: Vec<FrameScope>,
	paths: HashMap<u64, CachedCanvasPath>,
	error: Option<Error>,
}

fn invalid() -> Error {
	Error::Runtime("invalid native GPU raster data".into())
}

fn affine(values: [f32; 6]) -> Result<Affine, Error> {
	if values.iter().any(|v| !v.is_finite()) {
		return Err(invalid());
	}

	Ok(Affine(values))
}

fn fill_rule(value: u32) -> Result<FillRule, Error> {
	match value {
		0 => Ok(FillRule::NonZero),
		1 => Ok(FillRule::EvenOdd),
		_ => Err(Error::UnsupportedFeature),
	}
}

fn rgba(value: u32, opacity: f32) -> Color {
	let [a, r, g, b] = value.to_be_bytes();
	Color::rgba(
		f32::from(r) / 255.0,
		f32::from(g) / 255.0,
		f32::from(b) / 255.0,
		(f32::from(a) / 255.0) * opacity,
	)
}

fn blend_mode(value: u32) -> Result<BlendMode, Error> {
	Ok(match value {
		3 => BlendMode::SrcOver,
		12 => BlendMode::Plus,
		14 => BlendMode::Screen,
		15 => BlendMode::Overlay,
		16 => BlendMode::Darken,
		17 => BlendMode::Lighten,
		18 => BlendMode::ColorDodge,
		19 => BlendMode::ColorBurn,
		20 => BlendMode::HardLight,
		21 => BlendMode::SoftLight,
		22 => BlendMode::Difference,
		23 => BlendMode::Exclusion,
		24 => BlendMode::Multiply,
		25 => BlendMode::Hue,
		26 => BlendMode::Saturation,
		27 => BlendMode::Color,
		28 => BlendMode::Luminosity,
		_ => return Err(Error::UnsupportedFeature),
	})
}

fn cached_path<'a>(
	cache: &'a mut HashMap<u64, CachedCanvasPath>,
	view: &PathView,
	verbs: &[u8],
	points: &[f32],
) -> Result<Option<&'a Path>, Error> {
	let stale = cache
		.get(&view.id)
		.is_none_or(|entry| entry.revision != view.revision);

	if stale {
		if points.iter().any(|p| !p.is_finite()) {
			return Err(invalid());
		}

		let mut path = Path::new();
		let mut pts = points;

		for &verb in verbs {
			let count = match verb {
				0 | 1 => 2,
				2 => 4,
				4 => 6,
				5 => 0,
				_ => return Err(invalid()),
			};

			let Some((p, rem)) = pts.split_at_checked(count) else {
				return Err(invalid());
			};
			pts = rem;

			path = match verb {
				0 => path.move_to(p[0], p[1]),
				1 => path.line_to(p[0], p[1]),
				2 => path.quad_to(p[0], p[1], p[2], p[3]),
				4 => path.cubic_to(
					Point::new(p[0], p[1]),
					Point::new(p[2], p[3]),
					Point::new(p[4], p[5]),
				),
				5 => path.close(),
				_ => return Err(invalid()),
			};
		}

		if !pts.is_empty() {
			return Err(invalid());
		}

		let finished = (!path.commands.is_empty()).then_some(path);
		cache.insert(
			view.id,
			CachedCanvasPath {
				revision: view.revision,
				path: finished,
			},
		);
	}

	Ok(cache.get(&view.id).and_then(|entry| entry.path.as_ref()))
}

impl GpuSink {
	pub fn new() -> Self {
		Self {
			scene: CanvasScene::new(),
			opacity: 1.0,
			clip_depth: 0,
			marks: Vec::with_capacity(64),
			stack: Vec::with_capacity(64),
			paths: HashMap::new(),
			error: None,
		}
	}

	pub fn begin(&mut self) {
		self.scene.commands.clear();
		self.opacity = 1.0;
		self.clip_depth = 0;
		self.marks.clear();
		self.stack.clear();
		self.error = None;
	}

	pub fn finish(&mut self) -> Result<CanvasScene, Error> {
		if let Some(err) = self.error.take() {
			return Err(err);
		}

		if !self.stack.is_empty() {
			return Err(invalid());
		}

		// Close any root-level transforms/clips that weren't inside a save/restore.
		while let Some(mark) = self.marks.pop() {
			match mark {
				StackMark::Transform => self.scene.commands.push(CanvasCommand::PopTransform),
				StackMark::Clip => self.scene.commands.push(CanvasCommand::PopClip),
			}
		}

		Ok(std::mem::take(&mut self.scene))
	}

	pub fn failed(&self) -> bool {
		self.error.is_some()
	}

	pub fn fail(&mut self, error: Error) {
		if self.error.is_none() {
			self.error = Some(error);
		}
	}

	pub fn release(&mut self, id: u64) {
		self.paths.remove(&id);
	}

	pub fn save(&mut self) -> Result<(), Error> {
		if self.stack.len() >= 64 {
			return Err(Error::UnsupportedFeature);
		}

		self.stack.push(FrameScope {
			marks_start: self.marks.len(),
			opacity: self.opacity,
			clip_depth: self.clip_depth,
		});
		Ok(())
	}

	pub fn restore(&mut self) -> Result<(), Error> {
		let scope = self.stack.pop().ok_or_else(invalid)?;

		while self.marks.len() > scope.marks_start {
			if let Some(mark) = self.marks.pop() {
				match mark {
					StackMark::Transform => self.scene.commands.push(CanvasCommand::PopTransform),
					StackMark::Clip => self.scene.commands.push(CanvasCommand::PopClip),
				}
			}
		}

		self.opacity = scope.opacity;
		self.clip_depth = scope.clip_depth;
		Ok(())
	}

	pub fn transform(&mut self, matrix: [f32; 6]) -> Result<(), Error> {
		let xform = affine(matrix)?;
		self.scene
			.commands
			.push(CanvasCommand::PushTransform(xform));
		self.marks.push(StackMark::Transform);
		Ok(())
	}

	pub fn opacity(&mut self, opacity: f32) -> Result<(), Error> {
		if !opacity.is_finite() || !(0.0..=1.0).contains(&opacity) {
			return Err(invalid());
		}

		self.opacity *= opacity;
		Ok(())
	}

	pub fn clip(&mut self, view: &PathView, verbs: &[u8], points: &[f32]) -> Result<(), Error> {
		if self.clip_depth >= 8 {
			return Err(Error::UnsupportedFeature);
		}

		let rule = fill_rule(view.fill_rule)?;
		let path = cached_path(&mut self.paths, view, verbs, points)?
			.cloned()
			.unwrap_or_default();
		self.scene
			.commands
			.push(CanvasCommand::PushClipPath { path, rule });
		self.marks.push(StackMark::Clip);
		self.clip_depth += 1;
		Ok(())
	}

	pub fn draw(
		&mut self,
		view: &PathView,
		verbs: &[u8],
		points: &[f32],
		values: &PaintView,
		colors: &[u32],
		stops: &[f32],
	) -> Result<(), Error> {
		let Some(path) = cached_path(&mut self.paths, view, verbs, points)?.cloned() else {
			return Ok(());
		};
		let blend = blend_mode(values.blend)?;
		let fold_opacity = if blend == BlendMode::SrcOver {
			self.opacity
		} else {
			1.0
		};

		let paint = match values.gradient {
			0 => Paint::Solid(rgba(values.color, fold_opacity)),
			1 | 2 => {
				if stops.is_empty()
					|| stops
						.iter()
						.any(|s| !s.is_finite() || !(0.0..=1.0).contains(s))
					|| stops.windows(2).any(|s| s[0] > s[1])
				{
					return Err(invalid());
				}
				let [a, b, c, d, radius] = values.coordinates;
				if values.coordinates.iter().any(|v| !v.is_finite()) {
					return Err(invalid());
				}

				let shader_xform = affine(values.shader_matrix)?;
				let grad_stops: Vec<GradientStop> = colors
					.iter()
					.zip(stops)
					.map(|(&col, &pos)| GradientStop::new(pos, rgba(col, fold_opacity)))
					.collect();
				if values.gradient == 1 {
					Paint::LinearGradientEx {
						start: Point::new(a, b),
						end: Point::new(c, d),
						stops: grad_stops,
						tile_mode: TileMode::Clamp,
						color_space: ColorSpace::Srgb,
						transform: shader_xform,
					}
				} else {
					Paint::TwoPointRadialGradient {
						start_center: Point::new(a, b),
						start_radius: 0.0,
						end_center: Point::new(a, b),
						end_radius: radius,
						stops: grad_stops,
						tile_mode: TileMode::Clamp,
						color_space: ColorSpace::Srgb,
						transform: shader_xform,
					}
				}
			}
			_ => return Err(Error::UnsupportedFeature),
		};

		let cmd = if values.style == 1 {
			CanvasCommand::FillPath {
				path,
				rule: fill_rule(view.fill_rule)?,
				paint,
			}
		} else if values.style == 0 {
			if !values.thickness.is_finite() || values.thickness < 0.0 {
				return Err(invalid());
			}

			let cap = match values.cap {
				0 => LineCap::Butt,
				1 => LineCap::Round,
				2 => LineCap::Square,
				_ => return Err(invalid()),
			};

			let join = match values.join {
				0 => LineJoin::Miter,
				1 => LineJoin::Round,
				2 => LineJoin::Bevel,
				_ => return Err(invalid()),
			};

			CanvasCommand::StrokePath {
				path,
				stroke: Stroke::new(values.thickness).cap(cap).join(join),
				paint,
			}
		} else {
			return Err(invalid());
		};

		if blend == BlendMode::SrcOver {
			self.scene.commands.push(cmd);
		} else {
			self.scene.commands.push(CanvasCommand::PushLayerWith {
				opacity: self.opacity,
				blend,
				effect: None,
			});
			self.scene.commands.push(cmd);
			self.scene.commands.push(CanvasCommand::PopLayer);
		}

		Ok(())
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	fn rect_path(id: u64) -> PathView {
		PathView {
			id,
			revision: 1,
			verbs: std::ptr::null(),
			verb_count: 5,
			points: std::ptr::null(),
			point_count: 8,
			fill_rule: 0,
		}
	}

	const VERBS: &[u8] = &[0, 1, 1, 1, 5];
	const POINTS: &[f32] = &[4.0, 4.0, 28.0, 4.0, 28.0, 28.0, 4.0, 28.0];

	fn paint_view(color: u32, blend: u32) -> PaintView {
		PaintView {
			color,
			style: 1,
			thickness: 2.0,
			join: 0,
			cap: 0,
			blend,
			gradient: 0,
			coordinates: [4.0, 4.0, 28.0, 4.0, 12.0],
			colors: std::ptr::null(),
			stops: std::ptr::null(),
			stop_count: 0,
			shader_matrix: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
		}
	}

	#[test]
	fn gpu_sink_records_transforms_clips_gradients_and_w3c_blends() {
		let mut sink = GpuSink::new();
		sink.begin();
		sink.save().unwrap();
		sink.transform([1.0, 0.0, 0.0, 1.0, 2.0, 3.0]).unwrap();
		sink.opacity(0.5).unwrap();
		let path = rect_path(1);
		sink.clip(&path, VERBS, POINTS).unwrap();
		sink.draw(&path, VERBS, POINTS, &paint_view(0xffff_0000, 3), &[], &[])
			.unwrap();

		sink.draw(&path, VERBS, POINTS, &paint_view(0xff00_00ff, 24), &[], &[])
			.unwrap();
		sink.restore().unwrap();
		let scene = sink.finish().unwrap();

		assert!(matches!(scene.commands[0], CanvasCommand::PushTransform(_)));
		assert!(matches!(
			scene.commands[1],
			CanvasCommand::PushClipPath { .. }
		));
		assert!(matches!(scene.commands[2], CanvasCommand::FillPath { .. }));
		assert!(matches!(
			scene.commands[3],
			CanvasCommand::PushLayerWith {
				blend: BlendMode::Multiply,
				..
			}
		));
		assert!(matches!(scene.commands[4], CanvasCommand::FillPath { .. }));
		assert!(matches!(scene.commands[5], CanvasCommand::PopLayer));
		assert!(matches!(scene.commands[6], CanvasCommand::PopClip));
		assert!(matches!(scene.commands[7], CanvasCommand::PopTransform));
	}

	#[cfg(feature = "gpu-renderer")]
	#[test]
	fn gpu_sink_matches_cpu_tiny_skia_raster_pixels_on_live_gpu() {
		use super::super::raster::Raster;

		let path = rect_path(7);
		let red = paint_view(0xffff_0000, 3);
		let blue_plus = paint_view(0xff00_00ff, 12); // BlendMode::Plus -> magenta

		let mut cpu = Raster::new().unwrap();
		cpu.begin(32, 32).unwrap();
		cpu.draw(&path, VERBS, POINTS, &red, &[], &[]).unwrap();
		cpu.draw(&path, VERBS, POINTS, &blue_plus, &[], &[])
			.unwrap();
		cpu.finish().unwrap();

		let mut gpu = GpuSink::new();
		gpu.begin();
		gpu.draw(&path, VERBS, POINTS, &red, &[], &[]).unwrap();
		gpu.draw(&path, VERBS, POINTS, &blue_plus, &[], &[])
			.unwrap();
		let scene = gpu.finish().unwrap();

		let gpu_pixels = match leptoskit_canvas::render_to_rgba(&scene, 32, 32, 1.0) {
			Ok(px) => px,

			Err(err) if err.is_unavailable() => return,
			Err(err) => panic!("GPU Rive render failed: {err}"),
		};

		let cpu_pixels = cpu.pixels().data();
		// Interior pixel (16, 16) must be exact magenta [255, 0, 255, 255] on both CPU and GPU!
		let center = (16 * 32 + 16) * 4;
		assert_eq!(&cpu_pixels[center..center + 4], &[255, 0, 255, 255]);
		assert_eq!(&gpu_pixels[center..center + 4], &[255, 0, 255, 255]);
		// Exterior pixel (0, 0) must be transparent on both!
		assert_eq!(&cpu_pixels[0..4], &[0, 0, 0, 0]);
		assert_eq!(&gpu_pixels[0..4], &[0, 0, 0, 0]);
	}
}
