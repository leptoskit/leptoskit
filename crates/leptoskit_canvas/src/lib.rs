//! <!-- {=canvasSummary|trim|linePrefix:"//! ":true} -->
//!
//! It is the drawing model for custom graphics that native widgets cannot
//! express: a `Scene` lists shapes, paths, gradients, shadows, clips, and
//! layers in order, and the wgpu renderer draws it on the GPU. Apps can place
//! a `Canvas(CanvasId)` element in their UI tree and stream retained `LK2D`
//! ops to the host's `CanvasHub`.
//!
//! <!-- {/canvasSummary} -->
//!
//! A [`Scene`] and [`CanvasOp`] batch are plain data, so a Wasm guest can
//! build them and send them to its host. Hosts call [`Scene::sanitized`] (the
//! [`Renderer`] and [`RetainedCanvas`] do it for them) to bound every number,
//! list, and nesting depth before drawing.
//!
//! Rounded rectangles, borders, and box shadows are drawn as single quads
//! whose shader computes the shape's edge exactly, so they stay smooth at any
//! scale. Paths are cut into triangles with `lyon` (cached across frames) and
//! smoothed by hardware multisampling, while axis-aligned rectangular clips
//! use zero-cost hardware scissor rects.
//!
//! ```no_run
//! use leptoskit_canvas::Color;
//! use leptoskit_canvas::FillRule;
//! use leptoskit_canvas::Path;
//! use leptoskit_canvas::Rect;
//! use leptoskit_canvas::Scene;
//!
//! let scene = Scene::new()
//! 	.fill_rounded_rect(
//! 		Rect::new(10.0, 10.0, 80.0, 40.0),
//! 		8.0,
//! 		Color::rgb8(37, 99, 235),
//! 	)
//! 	.fill_path(
//! 		Path::new().circle(50.0, 80.0, 12.0),
//! 		FillRule::NonZero,
//! 		Color::BLACK,
//! 	);
//! # #[cfg(all(feature = "renderer", not(target_arch = "wasm32")))]
//! let pixels = leptoskit_canvas::render_to_rgba(&scene, 200, 200, 2.0)?;
//! # Ok::<(), Box<dyn std::error::Error>>(())
//! ```

#[cfg(feature = "renderer")]
mod atlas;
pub mod color;
#[cfg(feature = "renderer")]
pub mod compute;
#[cfg(feature = "renderer")]
pub mod effects;
#[cfg(feature = "renderer")]
mod encode;
pub mod font;
#[cfg(feature = "renderer")]
pub mod hub;
mod model;
pub mod motion;
pub mod path_ops;
pub mod protocol;
#[cfg(feature = "renderer")]
mod renderer;
mod sanitize;
pub mod spatial;
pub mod text;

#[cfg(feature = "renderer")]
pub use compute::ComputeFill;
#[cfg(feature = "renderer")]
pub use compute::ComputeVectorRenderer;
#[cfg(feature = "renderer")]
pub use effects::MAX_EFFECT_SOURCE_BYTES;
#[cfg(feature = "renderer")]
pub use effects::MAX_EFFECTS;
#[cfg(feature = "renderer")]
pub use effects::RuntimeEffectError;
#[cfg(feature = "renderer")]
pub use effects::validate_and_wrap_effect;
pub use font::FontError;
pub use font::FontFace;
pub use font::FontMetrics;
pub use font::MAX_FONT_BYTES;
pub use font::MAX_FONTS;
#[cfg(feature = "renderer")]
pub use hub::CanvasHub;
#[cfg(feature = "renderer")]
pub use hub::HubError;
#[cfg(feature = "renderer")]
pub use leptoskit_gpu;
pub use model::*;
pub use motion::InkSample;
pub use motion::InkStrokeBuilder;
pub use motion::SpringTrack;
pub use path_ops::PathBooleanOp;
pub use protocol::CanvasId;
pub use protocol::CanvasOp;
pub use protocol::DecodeError;
pub use protocol::EffectId;
pub use protocol::FontId;
pub use protocol::ImageId;
pub use protocol::MAX_CANVASES;
pub use protocol::MAX_OPS;
pub use protocol::MAX_RETAINED_PATHS;
pub use protocol::MAX_RETAINED_PICTURES;
pub use protocol::PathId;
pub use protocol::PictureId;
pub use protocol::RetainedCanvas;
pub use protocol::decode_ops;
pub use protocol::encode_ops;
#[cfg(feature = "renderer")]
pub use renderer::Error;
#[cfg(feature = "renderer")]
pub use renderer::MAX_IMAGES;
#[cfg(feature = "renderer")]
pub use renderer::Renderer;
#[cfg(all(feature = "renderer", not(target_arch = "wasm32")))]
pub use renderer::headless_device;
#[cfg(all(feature = "renderer", not(target_arch = "wasm32")))]
pub use renderer::render_to_rgba;
#[cfg(all(feature = "renderer", not(target_arch = "wasm32")))]
pub use renderer::render_to_rgba16f;
pub use sanitize::*;
pub use spatial::Damage;
pub use spatial::DamageTracker;
pub use spatial::SceneHitIndex;
pub use text::PositionedGlyph;
pub use text::TextLayout;
pub use text::layout_text;
pub use text::measure_text;
/// The wgpu the renderer is built on, so hosts create devices and textures
/// with the same version.
#[cfg(feature = "renderer")]
pub use wgpu;
