//! <!-- {=scene3dSummary|trim|linePrefix:"//! ":true} -->
//!
//! It draws 3D scenes the host owns: glTF models with skins, morph targets, and animation,
//! lit and shaded on the GPU with wgpu, physically based or in a hand-drawn style of banded
//! light and ink lines, in a `Scene3d` view. A guest describes a scene with compact ops and
//! hears back through events; the host animates and draws it on the display link, never in
//! the guest's frame loop.
//!
//! <!-- {/scene3dSummary} -->
//!
//! GPU 3D scenes for leptoskit.
//!
//! A guest describes a scene with [`Op`]s and the host owns it: models loaded
//! from glTF, their animation, lights, and the camera all live with the host,
//! which draws them with wgpu on the display link, never in the guest's frame
//! loop.
//!
//! Without the default `renderer` feature, the crate is only the ops and
//! events and their binary form, and builds for any target, Wasm guests
//! included.
// Proving that `Gpu` is `Send` walks wgpu's deep types past the default
// limit.
#![recursion_limit = "256"]

mod adaptation;
pub mod client;
mod contact_shadows;
mod local_exposure;
mod pointer;
mod protocol;
mod sanitize;

#[cfg(feature = "renderer")]
mod animation;
#[cfg(feature = "renderer")]
mod asset;
#[cfg(feature = "renderer")]
pub mod bvh;
#[cfg(feature = "renderer")]
mod casters;
#[cfg(feature = "renderer")]
mod changes;
#[cfg(feature = "renderer")]
pub mod compute_skin;
#[cfg(all(test, feature = "renderer"))]
mod dice;

#[cfg(feature = "renderer")]
mod environment;
#[cfg(feature = "renderer")]
pub mod gi_sky;
#[cfg(feature = "renderer")]
pub mod gltf;

#[cfg(feature = "renderer")]
mod gpu;
#[cfg(feature = "renderer")]
pub mod graph;
#[cfg(all(feature = "host", not(target_arch = "wasm32")))]
pub mod host;
#[cfg(feature = "renderer")]
pub mod ibl;

#[cfg(feature = "renderer")]
mod image;
#[cfg(feature = "renderer")]
pub mod ktx2;
#[cfg(feature = "renderer")]
pub mod lighting;
#[cfg(feature = "renderer")]
pub mod marks;
pub mod material_shader;
#[cfg(feature = "renderer")]
pub mod megabuffer;
#[cfg(feature = "renderer")]
pub mod meshlet;
#[cfg(feature = "renderer")]
mod mips;
#[cfg(feature = "renderer")]
mod morph;
#[cfg(feature = "renderer")]
mod morph_sums;
#[cfg(feature = "renderer")]
mod morphs;
#[cfg(feature = "renderer")]
mod post;
#[cfg(feature = "renderer")]
mod probes;
#[cfg(feature = "renderer")]
pub mod procedural;
#[cfg(feature = "renderer")]
mod raycast;

#[cfg(feature = "renderer")]
mod reload;
#[cfg(feature = "renderer")]
mod renderer;
#[cfg(feature = "renderer")]
pub mod screen_space;
#[cfg(feature = "renderer")]
mod shader;
#[cfg(feature = "renderer")]
mod skeleton;
#[cfg(feature = "renderer")]
mod sky;
#[cfg(feature = "renderer")]
mod surface;
#[cfg(feature = "renderer")]
mod tangent;
#[cfg(feature = "renderer")]
mod textures;
#[cfg(feature = "renderer")]
mod upload;

#[cfg(all(feature = "web", target_arch = "wasm32"))]
pub mod web;
#[cfg(feature = "renderer")]
mod world;
#[cfg(feature = "renderer")]
pub mod world_systems;

pub use adaptation::Adaptation;
#[cfg(feature = "renderer")]
pub use asset::Asset;
#[cfg(feature = "renderer")]
pub use asset::ClipLabel;
#[cfg(feature = "renderer")]
pub use asset::Piece;
#[cfg(feature = "renderer")]
pub use bvh::BoxTree;
#[cfg(feature = "renderer")]
pub use compute_skin::ComputeSkinner;
#[cfg(feature = "renderer")]
pub use compute_skin::SkinDispatch;
#[cfg(feature = "renderer")]
pub use compute_skin::compute_skin_shader_source;
pub use contact_shadows::ContactShadows;
#[cfg(feature = "renderer")]
pub use gi_sky::FroxelFogConfig;
#[cfg(feature = "renderer")]
pub use gi_sky::GpuParticle;
#[cfg(feature = "renderer")]
pub use gi_sky::GpuParticleSystem;
#[cfg(feature = "renderer")]
pub use gi_sky::IrradianceProbe;

#[cfg(feature = "renderer")]
pub use gi_sky::IrradianceVolume;
#[cfg(feature = "renderer")]
pub use gi_sky::ParticleSimParams;
#[cfg(feature = "renderer")]
pub use gi_sky::PhysicalSky;
#[cfg(feature = "renderer")]
pub use gi_sky::SdfHit;
#[cfg(feature = "renderer")]
pub use gi_sky::SdfPrimitive;
#[cfg(feature = "renderer")]
pub use gi_sky::SdfScene;
#[cfg(feature = "renderer")]
pub use gi_sky::particles_shader_source;
/// The math types the renderer's API takes, so hosts use the same version.
#[cfg(feature = "renderer")]
pub use glam;
#[cfg(feature = "renderer")]
pub use gltf::LoadError;
#[cfg(feature = "renderer")]
pub use gltf::LoadOptions;
#[cfg(feature = "renderer")]
pub use gltf::MAX_OUTLINE_SMOOTH_RINGS;
#[cfg(feature = "renderer")]
pub use gpu::Backend;
#[cfg(feature = "renderer")]
pub use gpu::Capabilities;
#[cfg(feature = "renderer")]
pub use gpu::Error;
#[cfg(feature = "renderer")]
pub use gpu::Gpu;
#[cfg(feature = "renderer")]
pub use gpu::GpuDevice;

#[cfg(feature = "renderer")]
pub use gpu::RenderTier;
#[cfg(feature = "renderer")]
pub use gpu::multiview_shader_source;
#[cfg(feature = "renderer")]
pub use graph::CompiledGraph;
#[cfg(feature = "renderer")]
pub use graph::FrameProfile;
#[cfg(feature = "renderer")]
pub use graph::GpuFrameTime;
#[cfg(feature = "renderer")]
pub use graph::GraphError;
#[cfg(feature = "renderer")]
pub use graph::PassKind;
#[cfg(feature = "renderer")]
pub use graph::PassTiming;
#[cfg(feature = "renderer")]
pub use graph::RenderGraph;
#[cfg(feature = "renderer")]
pub use graph::ResourceId;
#[cfg(feature = "renderer")]
pub use graph::TransientTextureDesc;
#[cfg(feature = "renderer")]
pub use ibl::BakedEnvironment;
#[cfg(feature = "renderer")]
pub use ibl::HdrImage;
#[cfg(feature = "renderer")]
pub use ibl::IblBaker;
#[cfg(feature = "renderer")]
pub use ibl::IblError;
#[cfg(feature = "renderer")]
pub use ibl::ibl_shader_source;
#[cfg(feature = "renderer")]
pub use ktx2::Ktx2Error;
#[cfg(feature = "renderer")]
pub use ktx2::Ktx2Format;
#[cfg(feature = "renderer")]
pub use ktx2::Ktx2Image;
#[cfg(feature = "renderer")]
pub use ktx2::Ktx2Level;
#[cfg(feature = "renderer")]
pub use lighting::CsmCascades;
#[cfg(feature = "renderer")]
pub use lighting::clustered_shader_source;
#[cfg(feature = "renderer")]
pub use lighting::compute_csm_cascades;
#[cfg(feature = "renderer")]
pub use lighting::compute_spot_shadow_matrix;
#[cfg(feature = "renderer")]
pub use lighting::csm_shader_source;
#[cfg(feature = "renderer")]
pub use lighting::forward_plus_shader_source;
pub use local_exposure::LiftCurve;
pub use local_exposure::LocalExposure;
pub use local_exposure::MAX_LIFT_POINTS;
#[cfg(feature = "renderer")]
pub use marks::MAX_SURFACE_MARKS;
#[cfg(feature = "renderer")]
pub use marks::MAX_SURFACE_MARKS_DESKTOP;
#[cfg(feature = "renderer")]
pub use marks::MAX_SURFACE_MARKS_MOBILE;
#[cfg(feature = "renderer")]
pub use marks::MarkAnchor;
#[cfg(feature = "renderer")]
pub use marks::MarkHandle;
#[cfg(feature = "renderer")]
pub use marks::MarkKind;
#[cfg(feature = "renderer")]
pub use marks::SurfaceMark;
#[cfg(feature = "renderer")]
pub use marks::SurfaceMarkBudget;
pub use material_shader::PreprocessedShader;
pub use material_shader::ShaderPreprocessError;
pub use material_shader::ShaderRegistry;
#[cfg(feature = "renderer")]
pub use megabuffer::BindlessMaterialRecord;
#[cfg(feature = "renderer")]
pub use megabuffer::BindlessMaterialTable;
#[cfg(feature = "renderer")]
pub use megabuffer::MegaAllocation;
#[cfg(feature = "renderer")]
pub use megabuffer::MegaBufferAllocator;
#[cfg(feature = "renderer")]
pub use megabuffer::MegaBufferPool;
#[cfg(feature = "renderer")]
pub use meshlet::DrawIndexedIndirectArgs;
#[cfg(feature = "renderer")]
pub use meshlet::GpuMeshlet;
#[cfg(feature = "renderer")]
pub use meshlet::GpuMeshletCuller;
#[cfg(feature = "renderer")]
pub use meshlet::MESHLET_MAX_TRIANGLES;
#[cfg(feature = "renderer")]
pub use meshlet::MESHLET_MAX_VERTICES;
#[cfg(feature = "renderer")]
pub use meshlet::MeshletCullStats;
#[cfg(feature = "renderer")]
pub use meshlet::MeshletMesh;
#[cfg(feature = "renderer")]
pub use meshlet::cull_hiz_shader_source;
#[cfg(feature = "renderer")]
pub use meshlet::extract_frustum_planes;
#[cfg(feature = "renderer")]
pub use morph::MorphTarget;
pub use pointer::PointerInput;
pub use pointer::PointerPhase;
#[cfg(feature = "renderer")]
pub use post::local_exposure_shader_source;
#[cfg(feature = "renderer")]
pub use post::post_shader_source;
#[cfg(feature = "renderer")]
pub use probes::LightProbes;
#[cfg(feature = "renderer")]
pub use probes::ProbeSettings;
#[cfg(feature = "renderer")]
pub use probes::ProbesError;
#[cfg(feature = "renderer")]
pub use probes::Standing;
#[cfg(feature = "renderer")]
pub use procedural::ProceduralMaterial;
#[cfg(feature = "renderer")]
pub use procedural::ProjectedDecal;
pub use protocol::*;
#[cfg(feature = "renderer")]
pub use renderer::*;
pub use sanitize::*;
#[cfg(feature = "renderer")]
pub use screen_space::ScreenSpaceConfig;
#[cfg(feature = "renderer")]
pub use screen_space::ScreenSpacePipelines;
#[cfg(feature = "renderer")]
pub use screen_space::halton_jitter_ndc;
#[cfg(feature = "renderer")]
pub use screen_space::taa_ss_shader_source;
#[cfg(feature = "renderer")]
pub use screen_space::visbuffer_shader_source;
#[cfg(feature = "renderer")]
pub use skeleton::Part;
#[cfg(feature = "renderer")]
pub use skeleton::PartPose;
/// The wgpu the renderer is built on, so hosts create devices, surfaces, and
/// textures with the same version.
#[cfg(feature = "renderer")]
pub use wgpu;
#[cfg(feature = "renderer")]
pub use world::SceneLimits;
#[cfg(feature = "renderer")]
pub use world::World;
#[cfg(feature = "renderer")]
pub use world_systems::CrowdAgent;
#[cfg(feature = "renderer")]
pub use world_systems::CrowdSimulator;
#[cfg(feature = "renderer")]
pub use world_systems::FoliageInstance;
#[cfg(feature = "renderer")]
pub use world_systems::FoliageScatter;
#[cfg(feature = "renderer")]
pub use world_systems::HeightfieldTerrain;
#[cfg(feature = "renderer")]
pub use world_systems::NavMesh;
#[cfg(feature = "renderer")]
pub use world_systems::NavPoly;

#[cfg(feature = "renderer")]
pub use world_systems::SceneInspectorSnapshot;
#[cfg(feature = "renderer")]
pub use world_systems::TerrainPatch;

#[cfg(feature = "renderer")]
impl Asset {
	/// Loads a model from the bytes of a `.glb` file, or of a `.gltf` file
	/// whose buffers and images are embedded as `data:` URIs.
	pub fn from_slice(bytes: &[u8]) -> Result<Self, LoadError> {
		gltf::load(bytes, &mut |path| {
			Err(format!("{path} is not embedded in the model"))
		})
	}

	/// Loads a model whose `.gltf` refers to files beside it. `resolve` reads
	/// one by its relative path, which is never outside the model's folder.
	pub fn from_slice_with(
		bytes: &[u8],
		mut resolve: impl FnMut(&str) -> Result<Vec<u8>, String>,
	) -> Result<Self, LoadError> {
		gltf::load(bytes, &mut resolve)
	}

	/// Like [`Self::from_slice_with`], but drops external image bytes after
	/// upload. Embedded images stay in memory. A second device can request
	/// the same files again. The reader runs synchronously during upload,
	/// so it must not call back into the renderer or its GPU cache.
	///
	/// Supply the original files for the life of the model. A missing or
	/// changed picture is named in the log, counted in
	/// [`FrameStats::unreadable_textures`] and left out of the material.
	pub fn from_slice_with_reloadable_images(
		bytes: &[u8],
		read: impl Fn(&str) -> Result<Vec<u8>, String> + Send + Sync + 'static,
	) -> Result<Self, LoadError> {
		let read: image::Reader = std::sync::Arc::new(read);
		gltf::load_model(
			bytes,
			LoadOptions::default(),
			&mut |path| read(path),
			Some(read.clone()),
			None,
		)
	}

	/// Loads a `.glb` or `.gltf` file from disk and drops both embedded and external
	/// image bytes from CPU memory once uploaded to the GPU.
	///
	/// Embedded GLB textures reload directly by seeking their byte range inside `path`
	/// if another GPU uploads the model later. Keep `path` unchanged for the life of the
	/// model; a missing or changed file is logged and counted in
	/// [`FrameStats::unreadable_textures`].
	#[cfg(not(target_arch = "wasm32"))]
	pub fn from_file_with_reloadable_images(
		path: impl AsRef<std::path::Path>,
	) -> Result<Self, LoadError> {
		Self::from_file_with_reloadable_images_and_options(path, LoadOptions::default())
	}

	/// Like [`Self::from_file_with_reloadable_images`], with explicit [`LoadOptions`].
	#[cfg(not(target_arch = "wasm32"))]
	pub fn from_file_with_reloadable_images_and_options(
		path: impl AsRef<std::path::Path>,
		options: LoadOptions,
	) -> Result<Self, LoadError> {
		let path = path.as_ref().to_path_buf();
		let bytes = std::fs::read(&path)
			.map_err(|error| LoadError::Resource(format!("{}: {error}", path.display())))?;
		let folder = path.parent().map_or_else(
			|| std::path::PathBuf::from("."),
			std::path::Path::to_path_buf,
		);
		let external: image::Reader = std::sync::Arc::new(move |name| {
			let target = folder.join(name);
			std::fs::read(&target).map_err(|error| format!("{}: {error}", target.display()))
		});
		let label = path.display().to_string();
		let embedded_path = path;
		let embedded: image::RangeReader =
			std::sync::Arc::new(move |range| read_file_range(&embedded_path, range));
		gltf::load_model(
			&bytes,
			options,
			&mut |name| external(name),
			Some(external.clone()),
			Some((label, embedded)),
		)
	}

	/// Loads a model from embedded `.glb` or `.gltf` bytes with explicit
	/// [`LoadOptions`] (such as welded outline-normal smoothing rings).
	pub fn from_slice_with_options(bytes: &[u8], options: LoadOptions) -> Result<Self, LoadError> {
		gltf::load_with_options(bytes, options, &mut |path| {
			Err(format!("{path} is not embedded in the model"))
		})
	}

	/// Loads a model whose `.gltf` refers to files beside it, with explicit
	/// [`LoadOptions`].
	pub fn from_slice_with_resolver_and_options(
		bytes: &[u8],
		options: LoadOptions,
		mut resolve: impl FnMut(&str) -> Result<Vec<u8>, String>,
	) -> Result<Self, LoadError> {
		gltf::load_with_options(bytes, options, &mut resolve)
	}
}

/// Reads an exact byte slice from `path` without loading the whole file.
#[cfg(all(feature = "renderer", not(target_arch = "wasm32")))]
fn read_file_range(
	path: &std::path::Path,
	range: std::ops::Range<usize>,
) -> Result<Vec<u8>, String> {
	use std::io::Read as _;
	use std::io::Seek as _;

	let len = range
		.end
		.checked_sub(range.start)
		.ok_or_else(|| "invalid byte range".to_owned())?;
	let mut file = std::fs::File::open(path).map_err(|error| error.to_string())?;
	file.seek(std::io::SeekFrom::Start(range.start as u64))
		.map_err(|error| error.to_string())?;
	let mut buffer = vec![0_u8; len];
	file.read_exact(&mut buffer)
		.map_err(|error| error.to_string())?;
	Ok(buffer)
}
