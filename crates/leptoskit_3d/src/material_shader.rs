//! Composable WGSL material shader pre-processor and hot-reload registry.
//!
//! Supports `#import <module_name>`, `#define <KEY> [VALUE]`, `#ifdef <KEY>`,
//! `#ifndef <KEY>`, `#else`, and `#endif` with cycle detection, recursion
//! bounds, built-in PBR shader modules (`leptoskit::constants`,
//! `leptoskit::fresnel`, `leptoskit::brdf`, `leptoskit::noise`,
//! `leptoskit::tonemap`), and hot-reload dependency invalidation.

use std::collections::HashMap;
use std::collections::HashSet;

/// Maximum recursive `#import` nesting depth allowed during preprocessing.
pub const MAX_IMPORT_DEPTH: usize = 16;

/// Errors returned when preprocessing a composable WGSL shader.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ShaderPreprocessError {
	/// An `#import` referenced a module not registered in [`ShaderRegistry`].
	UnknownModule(String),
	/// Circular `#import` dependency detected.
	CircularImport(String),
	/// `#import` nesting exceeded [`MAX_IMPORT_DEPTH`].
	MaxDepthExceeded,
	/// Unmatched `#else` or `#endif`, or unclosed `#ifdef`/`#ifndef`.
	MalformedConditional {
		/// Module name where the directive occurred.
		module: String,
		/// 1-based line number.
		line: usize,
		/// Human-readable reason.
		detail: &'static str,
	},
}

impl std::fmt::Display for ShaderPreprocessError {
	fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
		match self {
			Self::UnknownModule(name) => write!(f, "unknown WGSL shader module `{name}`"),
			Self::CircularImport(name) => write!(f, "circular WGSL `#import` involving `{name}`"),
			Self::MaxDepthExceeded => write!(f, "WGSL `#import` depth exceeded {MAX_IMPORT_DEPTH}"),
			Self::MalformedConditional {
				module,
				line,
				detail,
			} => write!(
				f,
				"malformed conditional directive in `{module}` at line {line}: {detail}"
			),
		}
	}
}

impl std::error::Error for ShaderPreprocessError {}

/// Output of preprocessing a shader entry point via [`ShaderRegistry::compile`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreprocessedShader {
	/// Fully expanded WGSL source ready for Naga / `wgpu::Device::create_shader_module`.
	pub wgsl: String,
	/// Names of all modules imported transitively (for hot-reload tracking).
	pub dependencies: Vec<String>,
	/// Registry generation at the time this shader was compiled.
	pub generation: u64,
}

/// Registry of composable WGSL shader modules with deterministic preprocessing
/// and hot-reload invalidation tracking.
#[derive(Clone, Debug)]
pub struct ShaderRegistry {
	modules: HashMap<String, String>,
	/// Maps `entry_name -> set of imported module names` for hot-reload invalidation.
	dependents: HashMap<String, HashSet<String>>,
	generation: u64,
}

impl Default for ShaderRegistry {
	fn default() -> Self {
		Self::new()
	}
}

impl ShaderRegistry {
	/// Creates a registry pre-populated with built-in `leptoskit::*` WGSL shader modules.
	#[must_use]
	pub fn new() -> Self {
		let mut registry = Self {
			modules: HashMap::new(),
			dependents: HashMap::new(),
			generation: 1,
		};
		registry.register("leptoskit::constants", BUILTIN_CONSTANTS_WGSL);
		registry.register("leptoskit::fresnel", BUILTIN_FRESNEL_WGSL);
		registry.register("leptoskit::brdf", BUILTIN_BRDF_WGSL);
		registry.register("leptoskit::noise", BUILTIN_NOISE_WGSL);
		registry.register("leptoskit::tonemap", BUILTIN_TONEMAP_WGSL);
		registry
	}

	/// Monotonic generation counter incremented on every module registration or update.
	#[must_use]
	pub const fn generation(&self) -> u64 {
		self.generation
	}

	/// Registers a named WGSL module (replacing any prior definition) and
	/// returns the names of any previously compiled shaders that depended on it
	/// so callers can hot-reload only affected GPU pipelines.
	pub fn register(&mut self, name: impl Into<String>, source: impl Into<String>) -> Vec<String> {
		let name = name.into();
		self.modules.insert(name.clone(), source.into());
		self.generation = self.generation.wrapping_add(1);
		let mut invalidated: Vec<String> = self
			.dependents
			.iter()
			.filter(|(_, deps)| deps.contains(&name))
			.map(|(entry, _)| entry.clone())
			.collect();
		invalidated.sort();
		invalidated
	}

	/// Returns the raw WGSL source for `name`, if registered.
	#[must_use]
	pub fn get(&self, name: &str) -> Option<&str> {
		self.modules.get(name).map(String::as_str)
	}

	/// Preprocesses a named entry shader with optional preprocessor `defines`,
	/// expanding all `#import` and `#ifdef`/`#ifndef` directives and recording
	/// its transitive module dependencies for hot-reload invalidation.
	pub fn compile(
		&mut self,
		entry_name: &str,
		source: &str,
		defines: &[(&str, &str)],
	) -> Result<PreprocessedShader, ShaderPreprocessError> {
		let mut define_map: HashMap<String, String> = defines
			.iter()
			.map(|&(k, v)| (k.to_owned(), v.to_owned()))
			.collect();
		let mut imported_once = HashSet::new();
		let mut import_stack = Vec::new();
		let mut dependencies = Vec::new();
		let mut out = String::with_capacity(source.len() + 512);

		self.expand(
			entry_name,
			source,
			0,
			&mut define_map,
			&mut imported_once,
			&mut import_stack,
			&mut dependencies,
			&mut out,
		)?;

		let dep_set: HashSet<String> = dependencies.iter().cloned().collect();
		self.dependents.insert(entry_name.to_owned(), dep_set);

		Ok(PreprocessedShader {
			wgsl: out,
			dependencies,
			generation: self.generation,
		})
	}

	#[allow(clippy::too_many_arguments)]
	fn expand(
		&self,
		module_name: &str,
		source: &str,
		depth: usize,
		defines: &mut HashMap<String, String>,
		imported_once: &mut HashSet<String>,
		import_stack: &mut Vec<String>,
		dependencies: &mut Vec<String>,
		out: &mut String,
	) -> Result<(), ShaderPreprocessError> {
		if depth > MAX_IMPORT_DEPTH {
			return Err(ShaderPreprocessError::MaxDepthExceeded);
		}

		// Each entry tracks (parent_active, branch_active, seen_else).
		let mut cond_stack: Vec<(bool, bool, bool)> = Vec::new();
		let is_active = |stack: &[(bool, bool, bool)]| {
			stack
				.last()
				.is_none_or(|&(parent, active, _)| parent && active)
		};

		for (idx, raw_line) in source.lines().enumerate() {
			let line_no = idx + 1;
			let trimmed = raw_line.trim();

			if let Some(rest) = trimmed.strip_prefix("#ifdef ") {
				let key = rest.trim();
				let parent = is_active(&cond_stack);
				cond_stack.push((parent, defines.contains_key(key), false));
				continue;
			}

			if let Some(rest) = trimmed.strip_prefix("#ifndef ") {
				let key = rest.trim();
				let parent = is_active(&cond_stack);

				cond_stack.push((parent, !defines.contains_key(key), false));
				continue;
			}

			if trimmed == "#else" {
				let Some((_, active, seen_else)) = cond_stack.last_mut() else {
					return Err(ShaderPreprocessError::MalformedConditional {
						module: module_name.to_owned(),
						line: line_no,
						detail: "`#else` without matching `#ifdef`/`#ifndef`",
					});
				};

				if *seen_else {
					return Err(ShaderPreprocessError::MalformedConditional {
						module: module_name.to_owned(),
						line: line_no,
						detail: "duplicate `#else` in conditional block",
					});
				}
				*active = !*active;
				*seen_else = true;
				continue;
			}

			if trimmed == "#endif" {
				if cond_stack.pop().is_none() {
					return Err(ShaderPreprocessError::MalformedConditional {
						module: module_name.to_owned(),
						line: line_no,
						detail: "`#endif` without matching `#ifdef`/`#ifndef`",
					});
				}

				continue;
			}

			if !is_active(&cond_stack) {
				continue;
			}

			if let Some(rest) = trimmed.strip_prefix("#define ") {
				let mut parts = rest.trim().splitn(2, char::is_whitespace);

				if let Some(key) = parts.next()
					&& !key.is_empty()
				{
					let val = parts
						.next()
						.map_or_else(String::new, |v| v.trim().to_owned());
					defines.insert(key.to_owned(), val);
				}
				continue;
			}

			if let Some(rest) = trimmed.strip_prefix("#import ") {
				let target = rest.trim().trim_matches('"');

				if import_stack.iter().any(|m| m == target) {
					return Err(ShaderPreprocessError::CircularImport(target.to_owned()));
				}

				if imported_once.contains(target) {
					continue;
				}

				let Some(mod_src) = self.modules.get(target) else {
					return Err(ShaderPreprocessError::UnknownModule(target.to_owned()));
				};
				imported_once.insert(target.to_owned());

				dependencies.push(target.to_owned());
				import_stack.push(target.to_owned());
				out.push_str("// -- begin import ");
				out.push_str(target);
				out.push('\n');
				self.expand(
					target,
					mod_src,
					depth + 1,
					defines,
					imported_once,
					import_stack,
					dependencies,
					out,
				)?;
				out.push_str("// -- end import ");
				out.push_str(target);
				out.push('\n');
				import_stack.pop();

				continue;
			}

			let mut line = raw_line.to_owned();

			for (k, v) in defines.iter() {
				if !v.is_empty() && line.contains(k.as_str()) {
					line = line.replace(k.as_str(), v.as_str());
				}
			}

			out.push_str(&line);
			out.push('\n');
		}

		if !cond_stack.is_empty() {
			return Err(ShaderPreprocessError::MalformedConditional {
				module: module_name.to_owned(),
				line: source.lines().count(),
				detail: "unclosed `#ifdef`/`#ifndef` block",
			});
		}

		Ok(())
	}
}

const BUILTIN_CONSTANTS_WGSL: &str = r"
const LK_PI: f32 = 3.14159265;
const LK_TAU: f32 = 6.28318530;
const LK_INV_PI: f32 = 0.31830989;
";

const BUILTIN_FRESNEL_WGSL: &str = r"
fn lk_fresnel_schlick(f0: vec3<f32>, cos_theta: f32) -> vec3<f32> {
	let m = clamp(1.0 - cos_theta, 0.0, 1.0);
	let m2 = m * m;
	return f0 + (vec3<f32>(1.0) - f0) * (m2 * m2 * m);
}

fn lk_ior_to_f0(ior: f32) -> f32 {
	let r = (ior - 1.0) / max(ior + 1.0, 1.0e-4);
	return r * r;
}
";

const BUILTIN_BRDF_WGSL: &str = r"
#import leptoskit::constants
#import leptoskit::fresnel

fn lk_ggx_distribution(n_dot_h: f32, alpha: f32) -> f32 {
	let a2 = alpha * alpha;
	let d = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
	return a2 / max(LK_PI * d * d, 1.0e-6);
}

fn lk_ggx_visibility(n_dot_v: f32, n_dot_l: f32, alpha: f32) -> f32 {
	let a2 = alpha * alpha;
	let gv = n_dot_l * sqrt(n_dot_v * n_dot_v * (1.0 - a2) + a2);
	let gl = n_dot_v * sqrt(n_dot_l * n_dot_l * (1.0 - a2) + a2);
	return 0.5 / max(gv + gl, 1.0e-5);
}
";

const BUILTIN_NOISE_WGSL: &str = r"
fn lk_hash3(p: vec3<f32>) -> f32 {
	var q = fract(p * 0.1031);
	q += dot(q, q.zyx + 31.32);
	return fract((q.x + q.y) * q.z);
}

fn lk_value_noise3(p: vec3<f32>) -> f32 {
	let i = floor(p);
	let f = fract(p);
	let u = f * f * (3.0 - 2.0 * f);
	let a = mix(lk_hash3(i), lk_hash3(i + vec3<f32>(1.0, 0.0, 0.0)), u.x);
	let b = mix(lk_hash3(i + vec3<f32>(0.0, 1.0, 0.0)), lk_hash3(i + vec3<f32>(1.0, 1.0, 0.0)), u.x);
	let c = mix(lk_hash3(i + vec3<f32>(0.0, 0.0, 1.0)), lk_hash3(i + vec3<f32>(1.0, 0.0, 1.0)), u.x);
	let d = mix(lk_hash3(i + vec3<f32>(0.0, 1.0, 1.0)), lk_hash3(i + vec3<f32>(1.0, 1.0, 1.0)), u.x);
	return mix(mix(a, b, u.y), mix(c, d, u.y), u.z);
}
";

const BUILTIN_TONEMAP_WGSL: &str = r"
fn lk_tonemap_reinhard(c: vec3<f32>) -> vec3<f32> {
	let l = dot(c, vec3<f32>(0.2126, 0.7152, 0.0722));
	return c / (1.0 + max(l, 0.0));
}
";

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn expands_imports_conditionals_and_tracks_hot_reload_invalidation() {
		let mut reg = ShaderRegistry::new();
		reg.register(
			"user::energy",
			r"
#import leptoskit::brdf
fn energy_glow(cos_t: f32) -> vec3<f32> {
#ifdef HIGH_INTENSITY
	return lk_fresnel_schlick(vec3<f32>(0.2, 0.8, 1.0), cos_t) * 4.0;
#else
	return lk_fresnel_schlick(vec3<f32>(0.2, 0.8, 1.0), cos_t);
#endif
}
",
		);

		let compiled = reg
			.compile(
				"crystal_mat",
				"#import user::energy\nfn shade(c: f32) -> vec3<f32> { return energy_glow(c); }\n",
				&[("HIGH_INTENSITY", "1")],
			)
			.expect("valid shader");
		assert!(compiled.wgsl.contains("LK_PI"));
		assert!(compiled.wgsl.contains("lk_fresnel_schlick"));
		assert!(compiled.wgsl.contains("* 4.0"));
		assert!(compiled.dependencies.contains(&"user::energy".to_owned()));
		assert!(
			compiled
				.dependencies
				.contains(&"leptoskit::brdf".to_owned())
		);

		let invalidated = reg.register("leptoskit::fresnel", BUILTIN_FRESNEL_WGSL);
		assert_eq!(invalidated, vec!["crystal_mat".to_owned()]);
	}

	#[test]
	fn detects_circular_and_missing_imports() {
		let mut reg = ShaderRegistry::new();
		reg.register("a", "#import b\n");
		reg.register("b", "#import a\n");
		let err = reg.compile("entry", "#import a\n", &[]).unwrap_err();
		assert!(matches!(err, ShaderPreprocessError::CircularImport(_)));

		let missing = reg
			.compile("entry2", "#import nope::mod\n", &[])
			.unwrap_err();
		assert!(matches!(missing, ShaderPreprocessError::UnknownModule(_)));
	}
}
