//! <!-- {=gpuSummary|trim|linePrefix:"//! ":true} -->
//!
//! Shared process-wide `wgpu` GPU substrate (`GpuHub::global`, `GpuDevice`, capability tier
//! probing, surface configuration, and device-lost recovery) shared across
//! `leptoskit_canvas`, `leptoskit_3d`, `leptoskit_rive`, and `leptoskit_game`.
//!
//! <!-- {/gpuSummary} -->
//!
//! Shared GPU substrate for leptoskit.
//!
//! `leptoskit_canvas`, `leptoskit_3d`, `leptoskit_rive`, and `leptoskit_game`
//! share a single process-wide [`GpuDevice`] through [`GpuHub::global`] so 2D
//! canvases, 3D scenes, vector animations, and game overlays share one
//! `wgpu::Device`, one `wgpu::Queue`, and zero-copy textures without creating
//! redundant GPU contexts.
//!
//! Devices negotiate optional modern features opportunistically (compute
//! shaders, storage buffers, HDR `Rgba16Float`, timestamps, multiview,
//! compressed texture formats, indirect draws) and classify adapters into
//! [`RenderTier::Modern`] (Metal, Vulkan, DX12, WebGPU) or
//! [`RenderTier::Compat`] (WebGL2 / OpenGL ES 3.0) via [`Capabilities`].

#![recursion_limit = "256"]
// The browser has one thread, where wgpu's types are neither `Send` nor
// `Sync`; the `Arc`s share them between renderers, not threads.
#![cfg_attr(target_arch = "wasm32", allow(clippy::arc_with_non_send_sync))]

mod device;
pub mod surface;

pub use device::Backend;
pub use device::Capabilities;
pub use device::GpuDevice;
pub use device::GpuError;
#[cfg(not(target_arch = "wasm32"))]
pub use device::GpuHub;
pub use device::RenderTier;
pub use surface::FrameAcquire;
pub use surface::SurfaceOptions;
pub use surface::acquire_frame;
pub use surface::configure_surface;
pub use surface::preferred_surface_format;
pub use surface::surface_alpha_mode;
/// The wgpu version every leptoskit GPU crate shares.
pub use wgpu;
