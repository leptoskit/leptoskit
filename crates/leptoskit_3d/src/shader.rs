//! The mesh shader, composed from the WGSL modules in `shader/`.
//!
//! A variant is a list of modules, joined in order. What differs between
//! variants is a whole module, never an edit to another module's text, so a
//! change to one cannot silently break the others. `docs/agents/3d.md` says
//! which module holds what, and how to add a variant.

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

/// The modules every variant has.
const COMMON: [Module; 15] = [
	module!("sky.wgsl"),
	module!("globals.wgsl"),
	module!("inputs.wgsl"),
	module!("vertex.wgsl"),
	module!("material.wgsl"),
	module!("brdf.wgsl"),
	module!("environment.wgsl"),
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
	/// [`Self::Forward`] drawing both eyes in one `MULTIVIEW` pass.
	Stereo,
}

impl MeshShader {
	/// Every variant, for the tests.
	#[cfg(all(test, not(target_arch = "wasm32")))]
	pub const ALL: [Self; 3] = [Self::Forward, Self::Clustered, Self::Stereo];

	/// The modules this variant is made of, in order, for `surface`.
	pub fn modules(self, surface: SurfaceKind) -> impl Iterator<Item = Module> {
		let own = match self {
			Self::Forward => [
				module!("view_mono.wgsl"),
				module!("shadows_none.wgsl"),
				module!("lights_none.wgsl"),
			],
			Self::Clustered => [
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

		COMMON.into_iter().chain([surface.module()]).chain(own)
	}

	/// This variant's WGSL for `surface`.
	pub fn source(self, surface: SurfaceKind) -> String {
		join(self.modules(surface))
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

/// Draws the map of the clouds' noise.
pub(crate) fn cloud_map_source() -> String {
	join([module!("sky.wgsl"), module!("cloud_map.wgsl")])
}

/// Fills an environment map from a sky.
pub(crate) fn sky_cube_source() -> String {
	join([module!("sky.wgsl"), module!("sky_cube.wgsl")])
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
