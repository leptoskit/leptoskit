//! The mesh shader, composed from the WGSL modules in `shader/`.
//!
//! A variant is a list of modules, joined in order. What differs between
//! variants is a whole module, never an edit to another module's text, so a
//! change to one cannot silently break the others. [`EXACT_CLIP`] is the only
//! exception. `docs/agents/3d.md` says which module holds what, and how to add a
//! variant.

/// One WGSL file in `shader/`.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Module {
	pub name: &'static str,
	pub source: &'static str,
}

macro_rules! module {
	($name:literal) => {
		Module {
			name: $name,
			source: include_str!(concat!("shader/", $name)),
		}
	};
}

/// How `vertex.wgsl` declares where a vertex is on screen, and how a shader does
/// that comes to the same place as another one to the last bit. Without that, the
/// depth drawn before the scene hides bits of what is drawn over it. WGSL has no
/// way to choose an attribute, or to share the fields of a struct.
const EXACT_CLIP: [[&str; 2]; 4] = [
	[
		"struct Varyings {\n\t@builtin(position) clip:",
		"struct Varyings {\n\t@builtin(position) @invariant clip:",
	],
	[
		"struct SlimVaryings {\n\t@builtin(position) clip:",
		"struct SlimVaryings {\n\t@builtin(position) @invariant clip:",
	],
	[
		"struct CompactVaryings {\n\t@builtin(position) clip:",
		"struct CompactVaryings {\n\t@builtin(position) @invariant clip:",
	],
	[
		"struct CompactNormalVaryings {\n\t@builtin(position) clip:",
		"struct CompactNormalVaryings {\n\t@builtin(position) @invariant clip:",
	],
];

/// The modules every variant has.
const COMMON: [Module; 19] = [
	module!("sky.wgsl"),
	module!("globals.wgsl"),
	module!("inputs.wgsl"),
	module!("vertex.wgsl"),
	module!("material.wgsl"),
	module!("brdf.wgsl"),
	module!("environment.wgsl"),
	module!("air.wgsl"),
	module!("probe_texel.wgsl"),
	module!("probes.wgsl"),
	module!("skin.wgsl"),
	module!("sky_background.wgsl"),
	module!("pbr.wgsl"),
	module!("toon.wgsl"),
	module!("ink.wgsl"),
	module!("print.wgsl"),
	module!("output.wgsl"),
	module!("mesh.wgsl"),
	module!("ground_shadow.wgsl"),
];

/// What a mesh shader reads its surface from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SurfaceKind {
	/// An ordinary material's textures.
	Material,
	/// The layers and the mask of [`Ground`](crate::asset::Ground).
	Ground,
}

impl SurfaceKind {
	/// Every kind, for the tests.
	#[cfg(all(test, not(target_arch = "wasm32")))]
	pub const ALL: [Self; 2] = [Self::Material, Self::Ground];

	fn module(self) -> Module {
		match self {
			Self::Material => module!("surface.wgsl"),
			Self::Ground => module!("ground.wgsl"),
		}
	}
}

/// A variant of the mesh shader. All of them have the same entry points.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MeshShader {
	/// The sun and the environment, with no storage buffers or shadow maps, so
	/// it runs on WebGL2 and OpenGL ES 3.0.
	Forward,
	/// [`Self::Forward`] with cascaded shadow maps and clustered punctual
	/// lights, read from `@group(3)`.
	Clustered,
	/// [`Self::Clustered`] with contact shadows, drawn over the depth that
	/// [`depth_first_source`] draws.
	Contact,
	/// [`Self::Forward`] drawing both eyes in one `MULTIVIEW` pass.
	Stereo,
}

impl MeshShader {
	/// Every variant, for the tests.
	#[cfg(all(test, not(target_arch = "wasm32")))]
	pub const ALL: [Self; 4] = [Self::Forward, Self::Clustered, Self::Contact, Self::Stereo];

	/// The modules this variant is made of, in order, for `surface`.
	pub fn modules(self, surface: SurfaceKind) -> impl Iterator<Item = Module> {
		const CONTACT: [Module; 2] = [module!("contact_map.wgsl"), module!("contact.wgsl")];
		const NO_CONTACT: [Module; 1] = [module!("contact_none.wgsl")];

		let own = match self {
			Self::Forward => [
				module!("view_mono.wgsl"),
				module!("shadows_none.wgsl"),
				module!("lights_none.wgsl"),
			],
			Self::Clustered | Self::Contact => [
				module!("view_mono.wgsl"),
				module!("shadows_cascaded.wgsl"),
				module!("lights_clustered.wgsl"),
			],
			Self::Stereo => [
				module!("view_stereo.wgsl"),
				module!("shadows_none.wgsl"),
				module!("lights_none.wgsl"),
			],
		};

		let contact: &[Module] = if self == Self::Contact {
			&CONTACT
		} else {
			&NO_CONTACT
		};

		COMMON
			.into_iter()
			.chain([surface.module()])
			.chain(own)
			.chain(contact.iter().copied())
	}

	/// This variant's WGSL for `surface`.
	pub fn source(self, surface: SurfaceKind) -> String {
		let mut source = join(self.modules(surface));

		if self == Self::Contact {
			for [clip, exact] in EXACT_CLIP {
				source = source.replacen(clip, exact, 1);
			}
		}

		source
	}
}

/// Draws where everything was in the last frame.
pub(crate) fn motion_source() -> String {
	join([
		module!("sky.wgsl"),
		module!("globals.wgsl"),
		module!("inputs.wgsl"),
		module!("vertex.wgsl"),
		module!("motion.wgsl"),
	])
}

/// Draws the scene's depth before anything is lit.
pub(crate) fn depth_first_source() -> String {
	join([
		module!("sky.wgsl"),
		module!("globals.wgsl"),
		module!("inputs.wgsl"),
		module!("vertex.wgsl"),
		module!("material.wgsl"),
		module!("depth_first.wgsl"),
	])
}

/// Finds how much light what is close to each surface keeps from it.
pub(crate) fn contact_search_source() -> String {
	join([module!("contact_map.wgsl"), module!("contact_search.wgsl")])
}

/// Draws the map of the clouds' noise.
pub(crate) fn cloud_map_source() -> String {
	join([module!("sky.wgsl"), module!("cloud_map.wgsl")])
}

/// Fills an environment map from a sky.
pub(crate) fn sky_cube_source() -> String {
	join([module!("sky.wgsl"), module!("sky_cube.wgsl")])
}

/// Finds the light of the haze that a scene's probes light.
pub(crate) fn lit_air_source() -> String {
	join([
		module!("sky.wgsl"),
		module!("globals.wgsl"),
		module!("air.wgsl"),
		module!("probe_texel.wgsl"),
		module!("lit_air.wgsl"),
	])
}

/// Shared modules joined into every surface-mark shader variant.
const MARKS_COMMON: [Module; 8] = [
	module!("sky.wgsl"),
	module!("globals.wgsl"),
	module!("inputs.wgsl"),
	module!("brdf.wgsl"),
	module!("environment.wgsl"),
	module!("air.wgsl"),
	module!("output.wgsl"),
	Module {
		name: "../marks.wgsl",
		source: include_str!("marks.wgsl"),
	},
];

/// Modern single-sample screen-space OBB decal shader (Metal, Vulkan, DX12, WebGPU).
pub(crate) fn marks_modern_source() -> String {
	join(
		MARKS_COMMON
			.into_iter()
			.chain([module!("marks_modern.wgsl")]),
	)
}

/// Modern MSAA screen-space OBB decal shader (preserves MSAA edges outside marks).
pub(crate) fn marks_msaa_source() -> String {
	join(MARKS_COMMON.into_iter().chain([module!("marks_msaa.wgsl")]))
}

/// WebGL2 / OpenGL ES 3.0 compatible tangent-plane quad decal fallback shader.
pub(crate) fn marks_compat_source() -> String {
	join(
		MARKS_COMMON
			.into_iter()
			.chain([module!("marks_compat.wgsl")]),
	)
}

/// Joins modules into one shader, each under a line with its name.
fn join(modules: impl IntoIterator<Item = Module>) -> String {
	let mut source = String::new();

	for module in modules {
		source.push_str("// shader/");
		source.push_str(module.name);
		source.push('\n');
		source.push_str(module.source);
	}
	source
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
