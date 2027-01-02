//! Validates the shaders and translates every entry point for each backend
//! the crate draws with: Metal Shading Language, SPIR-V for Vulkan, HLSL for
//! Direct3D 12, and GLSL ES 3.0 for OpenGL ES and WebGL2, within WebGL2's
//! limits on vertex inputs and varyings. The render tests compile the
//! shaders only for this machine's GPU; this compiles them for all of them,
//! with no GPU.

use naga::BinaryOperator;
use naga::Binding;
use naga::Block;
use naga::Expression;
use naga::Function;
use naga::Handle;
use naga::Literal;
use naga::MathFunction;
use naga::ShaderStage;
use naga::Statement;
use naga::TypeInner;
use naga::back::PipelineConstants;
use naga::back::glsl;
use naga::back::hlsl;
use naga::back::msl;
use naga::back::pipeline_constants::process_overrides;
use naga::back::spv;
use naga::valid::Capabilities;
use naga::valid::ModuleInfo;
use naga::valid::ValidationFlags;
use naga::valid::Validator;

use super::MeshShader;
use super::Module;
use super::SurfaceKind;
use super::join;
use crate::gpu::Coverage;
use crate::gpu::MeshClass;
use crate::gpu::Variant;
use crate::renderer::GLOBALS_STRIDE;
use crate::renderer::GlobalsUniform;

/// The shaders that must also run on WebGL2.
fn webgl2_shaders() -> [(&'static str, String); 7] {
	[
		("cloud_map.wgsl", super::cloud_map_source()),
		(
			"the forward mesh shader",
			MeshShader::Forward.source(SurfaceKind::Material),
		),
		(
			"the forward mesh shader for ground",
			MeshShader::Forward.source(SurfaceKind::Ground),
		),
		(
			"plain.wgsl",
			[
				include_str!("../renderer/water/common.wgsl"),
				include_str!("shadows_none.wgsl"),
				crate::water::LIGHTING,
				include_str!("../renderer/water/plain.wgsl"),
			]
			.concat(),
		),
		(
			"background.wgsl",
			include_str!("../background.wgsl").to_owned(),
		),
		(
			"adapting.wgsl",
			include_str!("../renderer/adapting.wgsl").to_owned(),
		),
		("marks_compat.wgsl", super::marks_compat_source()),
	]
}

/// WebGL2's guaranteed `MAX_VERTEX_ATTRIBS`, the lowest of every backend.
const MAX_VERTEX_INPUTS: usize = 16;
/// WebGL2's guaranteed `MAX_VARYING_VECTORS`.
const MAX_VARYINGS: usize = 15;

fn parse(name: &str, source: &str) -> (naga::Module, ModuleInfo) {
	let module = naga::front::wgsl::parse_str(source)
		.unwrap_or_else(|error| panic!("{}", error.emit_to_string_with_path(source, name)));
	// What wgpu grants every device, WebGL2 included: only the packing of
	// halves into 32-bit words.
	let info = Validator::new(
		ValidationFlags::all(),
		Capabilities::SHADER_FLOAT16_IN_FLOAT32,
	)
	.validate(&module)
	.unwrap_or_else(|error| panic!("{}", error.emit_to_string_with_path(source, name)));
	(module, info)
}

/// Joins `modules` and validates the result. An error names `variant`, and the
/// module and line it is in.
fn validate(
	variant: &str,
	modules: &[Module],
	capabilities: Capabilities,
) -> Result<(naga::Module, ModuleInfo), String> {
	let source = join(modules.iter().copied());
	let describe = |message: String, location: Option<naga::SourceLocation>| {
		let mut line = location.map_or(0, |location| location.line_number as usize);

		for module in modules {
			// Past the line with the module's name.
			line = line.saturating_sub(1);
			let lines = module.source.lines().count();

			if (1..=lines).contains(&line) {
				return format!(
					"variant {variant}, module {}, line {line}: {message}",
					module.name
				);
			}
			line = line.saturating_sub(lines);
		}
		format!("variant {variant}: {message}")
	};
	let module = naga::front::wgsl::parse_str(&source)
		.map_err(|error| describe(error.emit_to_string(&source), error.location(&source)))?;
	let info = Validator::new(ValidationFlags::all(), capabilities)
		.validate(&module)
		.map_err(|error| describe(error.emit_to_string(&source), error.location(&source)))?;
	Ok((module, info))
}

fn compile(variant: MeshShader) -> (naga::Module, ModuleInfo) {
	compile_for(variant, SurfaceKind::Material)
}

fn compile_for(variant: MeshShader, surface: SurfaceKind) -> (naga::Module, ModuleInfo) {
	let capabilities = match variant {
		MeshShader::Forward | MeshShader::Clustered | MeshShader::Contact => {
			Capabilities::SHADER_FLOAT16_IN_FLOAT32
		}
		MeshShader::Stereo => Capabilities::SHADER_FLOAT16_IN_FLOAT32 | Capabilities::MULTIVIEW,
	};
	let modules: Vec<Module> = variant.modules(surface).collect();
	validate(
		&format!("{variant:?} for {surface:?}"),
		&modules,
		capabilities,
	)
	.unwrap_or_else(|error| panic!("{error}"))
}

#[test]
fn every_variant_composes_with_the_same_entry_points() {
	let entry_points = |variant, surface| {
		let (module, _) = compile_for(variant, surface);
		let mut names: Vec<String> = module
			.entry_points
			.into_iter()
			.map(|entry| entry.name)
			.collect();
		names.sort();
		names
	};
	let forward = entry_points(MeshShader::Forward, SurfaceKind::Material);
	assert!(!forward.is_empty());

	for variant in MeshShader::ALL {
		for surface in SurfaceKind::ALL {
			assert_eq!(
				entry_points(variant, surface),
				forward,
				"{variant:?} for {surface:?}"
			);
		}
	}
}

/// WebGPU and WebGL2 promise that a stage can read 16 textures, and no more.
#[test]
fn every_surface_fits_the_textures_a_stage_can_read() {
	const MOST: usize = 16;

	for variant in MeshShader::ALL {
		for surface in SurfaceKind::ALL {
			let (module, info) = compile_for(variant, surface);
			let fragments = module
				.entry_points
				.iter()
				.enumerate()
				.filter(|(_, entry)| entry.stage == ShaderStage::Fragment);

			for (index, entry) in fragments {
				let used = info.get_entry_point(index);
				let textures = module
					.global_variables
					.iter()
					.filter(|(handle, _)| !used[*handle].is_empty())
					.filter(|(_, variable)| {
						matches!(module.types[variable.ty].inner, TypeInner::Image { .. })
					})
					.count();
				println!("{variant:?}, {surface:?}, {}: {textures}", entry.name);
				assert!(
					textures <= MOST,
					"{} reads {textures} textures in {variant:?} for {surface:?}",
					entry.name
				);
			}
		}
	}
}

#[test]
fn a_broken_module_is_named() {
	let error_of = |broken: &str, source: &'static str| {
		let modules: Vec<Module> = MeshShader::Clustered
			.modules(SurfaceKind::Material)
			.map(|module| Module {
				source: if module.name == broken {
					source
				} else {
					module.source
				},
				..module
			})
			.collect();
		validate(
			"Clustered",
			&modules,
			Capabilities::SHADER_FLOAT16_IN_FLOAT32,
		)
		.expect_err("the module is broken")
	};
	// One that does not parse, and one that parses and is not valid.
	let error = error_of(
		"shadows_cascaded.wgsl",
		"// Broken.\nfn sun_visibility( {}\n",
	);
	assert!(
		error.starts_with("variant Clustered, module shadows_cascaded.wgsl, line 2:"),
		"{error}"
	);
	let error = error_of(
		"lights_clustered.wgsl",
		"fn punctual_light(a: vec3<f32>, b: vec2<f32>, c: f32, d: vec3<f32>, e: vec3<f32>, f: vec3<f32>, g: \
		 Reflectance, h: f32, i: f32) -> vec3<f32> {\n	return 1u;\n}\n",
	);
	assert!(
		error.starts_with("variant Clustered, module lights_clustered.wgsl, line "),
		"{error}"
	);
}

/// A field added to only one of the two `Globals`, or padding that differs,
/// would shift what every later field or the second eye reads.
#[test]
fn globals_are_the_same_size_in_rust_and_wgsl() {
	for variant in MeshShader::ALL {
		let (module, _) = compile(variant);
		let globals = module
			.types
			.iter()
			.find(|(_, ty)| ty.name.as_deref() == Some("Globals"))
			.expect("the mesh shader defines Globals")
			.1;
		assert_eq!(
			globals.inner.size(module.to_ctx()) as usize,
			size_of::<GlobalsUniform>(),
			"{variant:?}"
		);
	}

	let (stereo, _) = compile(MeshShader::Stereo);
	let (_, views) = stereo
		.global_variables
		.iter()
		.find(|(_, variable)| variable.name.as_deref() == Some("views"))
		.expect("the stereo shader binds both views' globals");
	let TypeInner::Array { stride, .. } = stereo.types[views.ty].inner else {
		panic!("views is an array");
	};
	assert_eq!(u64::from(stride), GLOBALS_STRIDE);
}

/// The user locations a binding or a struct of bindings takes.
fn locations(module: &naga::Module, ty: Handle<naga::Type>, binding: Option<&Binding>) -> Vec<u32> {
	match (binding, &module.types[ty].inner) {
		(Some(Binding::Location { location, .. }), _) => vec![*location],
		(None, TypeInner::Struct { members, .. }) => members
			.iter()
			.flat_map(|member| locations(module, member.ty, member.binding.as_ref()))
			.collect(),
		(Some(Binding::BuiltIn(_)) | None, _) => Vec::new(),
	}
}

#[test]
fn shaders_translate_for_every_backend() {
	for (name, source) in webgl2_shaders() {
		translate_webgl2(name, &source, &PipelineConstants::default());
	}

	for (name, source, constants) in each_set(MeshShader::Forward) {
		translate_webgl2(&name, &source, &constants);
	}
}

/// Every set of pipelines that a mesh shader has: what it is, its source, and
/// what its pipelines tell that.
fn each_set(shader: MeshShader) -> impl Iterator<Item = (String, String, PipelineConstants)> {
	let sets = MeshClass::ALL.into_iter().flat_map(|class| {
		[Coverage::Solid, Coverage::Covered].map(|coverage| Variant {
			coverage,
			..Variant::simplest(class)
		})
	});
	// Ground is never cut out.
	let sets = sets.filter(|set| !(set.class.is_ground() && set.coverage == Coverage::Covered));

	sets.map(move |set| {
		let surface = if set.class.is_ground() {
			SurfaceKind::Ground
		} else {
			SurfaceKind::Material
		};
		let (name, parts) = set.parts();
		(
			format!("{shader:?} for {set:?}"),
			shader.source(surface),
			PipelineConstants::from_iter([(name.to_owned(), parts)]),
		)
	})
}

/// Writes a shader in every language, with these constants.
fn translate_webgl2(name: &str, source: &str, constants: &PipelineConstants) {
	let (module, info) = parse(name, source);
	let (module, info) = process_overrides(&module, &info, None, constants)
		.unwrap_or_else(|error| panic!("{name} with {constants:?}: {error}"));

	msl::write_string(
		&module,
		&info,
		&msl::Options::default(),
		&msl::PipelineOptions::default(),
	)
	.unwrap_or_else(|error| panic!("{name} as MSL: {error}"));
	spv::write_vec(&module, &info, &spv::Options::default(), None)
		.unwrap_or_else(|error| panic!("{name} as SPIR-V: {error}"));
	let mut hlsl_source = String::new();
	hlsl::Writer::new(
		&mut hlsl_source,
		&hlsl::Options::default(),
		&hlsl::PipelineOptions::default(),
	)
	.write(&module, &info, None)
	.unwrap_or_else(|error| panic!("{name} as HLSL: {error}"));

	for entry in &module.entry_points {
		let mut glsl_source = String::new();
		let options = glsl::Options {
			version: glsl::Version::Embedded {
				version: 300,
				is_webgl: true,
			},
			..glsl::Options::default()
		};
		let pipeline = glsl::PipelineOptions {
			shader_stage: entry.stage,
			entry_point: entry.name.clone(),
			multiview: None,
		};
		glsl::Writer::new(
			&mut glsl_source,
			&module,
			&info,
			&options,
			&pipeline,
			naga::proc::BoundsCheckPolicies::default(),
		)
		.and_then(|mut writer| writer.write())
		.unwrap_or_else(|error| panic!("{name}'s {} as GLSL ES 3.0: {error}", entry.name));
	}
}

#[test]
fn multiview_shader_translates_for_msl_spv_and_hlsl() {
	for (_, source, constants) in each_set(MeshShader::Stereo) {
		translate_stereo(&source, &constants);
	}
}

fn translate_stereo(source: &str, constants: &PipelineConstants) {
	let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|error| {
		panic!(
			"{}",
			error.emit_to_string_with_path(source, "shader_multiview.wgsl")
		)
	});
	let info = Validator::new(
		ValidationFlags::all(),
		Capabilities::MULTIVIEW | Capabilities::SHADER_FLOAT16_IN_FLOAT32,
	)
	.validate(&module)
	.unwrap_or_else(|error| {
		panic!(
			"{}",
			error.emit_to_string_with_path(source, "shader_multiview.wgsl")
		)
	});
	let (module, info) = process_overrides(&module, &info, None, constants)
		.unwrap_or_else(|error| panic!("shader_multiview.wgsl with {constants:?}: {error}"));

	msl::write_string(
		&module,
		&info,
		&msl::Options {
			lang_version: (2, 3),
			..msl::Options::default()
		},
		&msl::PipelineOptions::default(),
	)
	.unwrap_or_else(|error| panic!("shader_multiview.wgsl as MSL: {error}"));
	spv::write_vec(&module, &info, &spv::Options::default(), None)
		.unwrap_or_else(|error| panic!("shader_multiview.wgsl as SPIR-V: {error}"));
	let mut hlsl_source = String::new();
	hlsl::Writer::new(
		&mut hlsl_source,
		&hlsl::Options {
			shader_model: hlsl::ShaderModel::V6_1,
			..hlsl::Options::default()
		},
		&hlsl::PipelineOptions::default(),
	)
	.write(&module, &info, None)
	.unwrap_or_else(|error| panic!("shader_multiview.wgsl as HLSL: {error}"));
}

#[test]
fn modern_tier_shaders_translate_for_msl_spv_and_hlsl() {
	let forward_plus = crate::forward_plus_shader_source();
	let mut registry = crate::ShaderRegistry::new();
	let custom_pbr = registry
		.compile(
			"custom_test",
			r"
#import leptoskit::brdf
#import leptoskit::noise
#import leptoskit::tonemap
@fragment
fn fs_custom(@location(0) n: vec3<f32>, @location(1) v: vec3<f32>) -> @location(0) vec4<f32> {
	let f0 = vec3<f32>(lk_ior_to_f0(1.5));
	let f = lk_fresnel_schlick(f0, max(dot(normalize(n), normalize(v)), 0.0));
	let d = lk_ggx_distribution(0.9, 0.25);
	let g = lk_ggx_visibility(0.8, 0.8, 0.25);
	let grain = lk_value_noise3(n * 4.0);
	return vec4<f32>(lk_tonemap_reinhard(f * d * g + vec3<f32>(grain * 0.1)), 1.0);
}
",
			&[],
		)
		.expect("custom composable shader compiles");
	let sky_cube = super::sky_cube_source();
	let lit_air = super::lit_air_source();
	let water = [
		include_str!("../renderer/water/common.wgsl"),
		include_str!("shadows_cascaded.wgsl"),
		crate::water::LIGHTING,
		include_str!("../renderer/surroundings.wgsl"),
		include_str!("../renderer/water.wgsl"),
	]
	.concat();
	let ground = MeshShader::Clustered.source(SurfaceKind::Ground);
	let motion = super::motion_source();
	let depth_first = super::depth_first_source();
	let contact_search = super::contact_search_source();
	let marks_modern = super::marks_modern_source();
	let marks_msaa = super::marks_msaa_source();
	let shaders: [(&str, &str); 23] = [
		("motion.wgsl", &motion),
		("depth_first.wgsl", &depth_first),
		("contact_search.wgsl", &contact_search),
		("marks_modern.wgsl", &marks_modern),
		("marks_msaa.wgsl", &marks_msaa),
		("over_time.wgsl", include_str!("../over_time.wgsl")),
		("water.wgsl", &water),
		(
			"step.wgsl",
			concat!(
				include_str!("../renderer/water/common.wgsl"),
				include_str!("../renderer/water/step.wgsl")
			),
		),
		("sky_cube.wgsl", &sky_cube),
		("lit_air.wgsl", &lit_air),
		("post.wgsl", crate::post_shader_source()),
		("local_exposure.wgsl", crate::local_exposure_shader_source()),
		("clustered.wgsl", crate::clustered_shader_source()),
		("shadow_csm.wgsl", crate::csm_shader_source()),
		("ibl.wgsl", crate::ibl_shader_source()),
		("compute_skin.wgsl", crate::compute_skin_shader_source()),
		("cull_hiz.wgsl", crate::cull_hiz_shader_source()),
		("visbuffer.wgsl", crate::visbuffer_shader_source()),
		("taa_ss.wgsl", crate::taa_ss_shader_source()),
		("particles.wgsl", crate::particles_shader_source()),
		("shader_forward_plus.wgsl", &forward_plus),
		("the clustered mesh shader for ground", &ground),
		("custom_registry.wgsl", &custom_pbr.wgsl),
	];

	for (name, source) in shaders {
		translate_modern(name, source, &PipelineConstants::default());
	}

	// The pipelines for scenes with lamps and no shadows.
	let without = PipelineConstants::from_iter([("SHADOW_MAPS".into(), 0.0)]);

	for shader in [MeshShader::Clustered, MeshShader::Contact] {
		for (name, source, constants) in each_set(shader) {
			translate_modern(&name, &source, &constants);
		}

		let source = shader.source(SurfaceKind::Material);
		translate_modern(&format!("{shader:?} without shadows"), &source, &without);
	}
}

/// Meshes with contact shadows are drawn over a depth that another shader drew.
/// Every other shader stays as it is, to the last bit.
#[test]
fn only_what_is_drawn_twice_has_exact_positions() {
	for variant in MeshShader::ALL {
		for surface in SurfaceKind::ALL {
			let source = variant.source(surface);
			let exact = if variant == MeshShader::Contact { 4 } else { 0 };
			assert_eq!(source.matches("@invariant").count(), exact, "{variant:?}");
		}
	}

	let depth_first = super::depth_first_source();
	let positions = depth_first.matches("@builtin(position) @invariant").count();
	assert_eq!(positions, 3, "whole, skinned, and cut out");
}

/// Water, haze, and particles have shaders of their own, and light them with
/// the mesh shader's `sun_visibility`.
#[test]
fn a_shader_without_the_meshs_modules_can_ask_for_the_sun() {
	let source = concat!(
		include_str!("shadows_cascaded.wgsl"),
		r"
@fragment
fn fs_haze(@location(0) at: vec4<f32>) -> @location(0) vec4<f32> {
	return vec4<f32>(sun_visibility(at.xyz, vec3<f32>(0.0), at.w));
}
"
	);

	for shadows in [0.0, 1.0] {
		let constants = PipelineConstants::from_iter([("SHADOW_MAPS".into(), shadows)]);
		translate_modern("shadows_cascaded.wgsl alone", source, &constants);
	}
}

/// Writes a shader in each language of the modern tier, with these constants.
fn translate_modern(name: &str, source: &str, constants: &PipelineConstants) {
	let (module, info) = parse(name, source);
	let (module, info) = process_overrides(&module, &info, None, constants)
		.unwrap_or_else(|error| panic!("{name} with {constants:?}: {error}"));

	msl::write_string(
		&module,
		&info,
		&msl::Options {
			lang_version: (2, 3),
			..msl::Options::default()
		},
		&msl::PipelineOptions::default(),
	)
	.unwrap_or_else(|error| panic!("{name} as MSL: {error}"));
	spv::write_vec(&module, &info, &spv::Options::default(), None)
		.unwrap_or_else(|error| panic!("{name} as SPIR-V: {error}"));
	let mut hlsl_source = String::new();
	hlsl::Writer::new(
		&mut hlsl_source,
		&hlsl::Options {
			shader_model: hlsl::ShaderModel::V6_0,
			..hlsl::Options::default()
		},
		&hlsl::PipelineOptions::default(),
	)
	.write(&module, &info, None)
	.unwrap_or_else(|error| panic!("{name} as HLSL: {error}"));
}

#[test]
fn vertex_stages_fit_webgl2() {
	let mut vertex_stages = 0;

	for (name, source) in webgl2_shaders() {
		let (module, _) = parse(name, &source);

		for entry in module
			.entry_points
			.iter()
			.filter(|entry| entry.stage == ShaderStage::Vertex)
		{
			let inputs: Vec<u32> = entry
				.function
				.arguments
				.iter()
				.flat_map(|argument| locations(&module, argument.ty, argument.binding.as_ref()))
				.collect();
			let outputs = entry.function.result.as_ref().map_or(Vec::new(), |result| {
				locations(&module, result.ty, result.binding.as_ref())
			});
			assert!(
				inputs.len() <= MAX_VERTEX_INPUTS
					&& inputs
						.iter()
						.all(|location| (*location as usize) < MAX_VERTEX_INPUTS),
				"{name}'s {} reads {inputs:?}",
				entry.name
			);
			assert!(
				outputs.len() <= MAX_VARYINGS,
				"{name}'s {} writes {outputs:?}",
				entry.name
			);
			vertex_stages += 1;
		}
	}

	// The mesh's two (static, skinned), the outline's two, the knockout's two,
	// and the background's and shadow's: a stage renamed or dropped should be
	// noticed here.
	assert!(vertex_stages >= 8, "{vertex_stages}");
}

fn positive_literal(
	module: &naga::Module,
	expr: Handle<Expression>,
	func: &Function,
) -> Option<f32> {
	match func.expressions[expr] {
		Expression::Literal(Literal::F32(value)) if value > 0.0 => Some(value),
		Expression::Constant(handle) => {
			match module.global_expressions[module.constants[handle].init] {
				Expression::Literal(Literal::F32(value)) if value > 0.0 => Some(value),
				_ => None,
			}
		}
		_ => None,
	}
}

fn literal_f32(module: &naga::Module, expr: Handle<Expression>, func: &Function) -> Option<f32> {
	match func.expressions[expr] {
		Expression::Literal(Literal::F32(value)) => Some(value),
		Expression::Constant(handle) => {
			match module.global_expressions[module.constants[handle].init] {
				Expression::Literal(Literal::F32(value)) => Some(value),
				_ => None,
			}
		}
		_ => None,
	}
}

/// Whether `expr` (or an expression it depends on) floors a width with a
/// positive `max(..., eps)` or `clamp(..., eps, ...)` so `smoothstep(a, b, x)`
/// always has `a < b` even when `fwidth(...) == 0.0`.
fn has_positive_floor(module: &naga::Module, func: &Function, expr: Handle<Expression>) -> bool {
	match func.expressions[expr] {
		Expression::Math {
			fun: MathFunction::Max,
			arg,
			arg1: Some(arg1),
			..
		} => {
			positive_literal(module, arg, func).is_some()
				|| positive_literal(module, arg1, func).is_some()
		}
		Expression::Math {
			fun: MathFunction::Clamp,
			arg1: Some(low),
			..
		} => positive_literal(module, low, func).is_some(),
		Expression::Binary { left, right, .. } => {
			has_positive_floor(module, func, left) || has_positive_floor(module, func, right)
		}
		Expression::Unary { expr, .. } | Expression::Swizzle { vector: expr, .. } => {
			has_positive_floor(module, func, expr)
		}
		_ => false,
	}
}

#[test]
fn smoothstep_bounds_are_strictly_ordered_on_flat_faces() {
	let (module, _) = compile(MeshShader::Forward);
	let functions = module
		.functions
		.iter()
		.map(|(_, func)| func)
		.chain(module.entry_points.iter().map(|entry| &entry.function));
	let mut checked = 0;

	for func in functions {
		for (_, expr) in func.expressions.iter() {
			let Expression::Math {
				fun: MathFunction::SmoothStep,
				arg: low,
				arg1: Some(high),
				..
			} = *expr
			else {
				continue;
			};
			checked += 1;
			let ordered_constants = literal_f32(&module, low, func)
				.zip(literal_f32(&module, high, func))
				.is_some_and(|(a, b)| a < b);
			assert!(
				ordered_constants
					|| has_positive_floor(&module, func, low)
					|| has_positive_floor(&module, func, high),
				"smoothstep in {:?} has no positive floor on its bounds (undefined when fwidth == \
				 0)",
				func.name
			);
		}
	}

	assert!(
		checked >= 7,
		"expected all shader smoothsteps, saw {checked}"
	);
}

fn block_has_if(block: &Block) -> bool {
	block.iter().any(|statement| match statement {
		Statement::If { .. } => true,
		Statement::Block(inner) => block_has_if(inner),
		Statement::Loop {
			body, continuing, ..
		} => block_has_if(body) || block_has_if(continuing),
		_ => false,
	})
}

#[test]
fn toon_light_guards_backlit_half_vector_and_specular() {
	let (module, _) = compile(MeshShader::Forward);
	let (_, toon_light) = module
		.functions
		.iter()
		.find(|(_, func)| func.name.as_deref() == Some("toon_light"))
		.expect("the mesh shader defines toon_light");

	let has_raw_normalize = toon_light.expressions.iter().any(|(_, expr)| {
		matches!(
			expr,
			Expression::Math {
				fun: MathFunction::Normalize,
				..
			}
		)
	});
	assert!(
		!has_raw_normalize,
		"toon_light calls normalize(l + v), which is NaN when directly backlit (l == -v)"
	);

	let has_floored_inv_sqrt = toon_light.expressions.iter().any(|(_, expr)| {
		matches!(
			*expr,
			Expression::Math {
				fun: MathFunction::InverseSqrt,
				arg,
				..
			} if has_positive_floor(&module, toon_light, arg)
		)
	});
	assert!(
		has_floored_inv_sqrt,
		"toon_light must normalize l + v via inverseSqrt(max(dot(h, h), eps))"
	);
	assert!(
		block_has_if(&toon_light.body),
		"toon_light must guard specular highlight evaluation on globals.style.w > 0.0"
	);
}

struct CallSite {
	condition: Option<Handle<Expression>>,
	result: Option<Handle<Expression>>,
}

/// Finds the condition of the innermost `if` enclosing a call to `target`,
/// along with the call's result expression handle.
fn innermost_if_around_call(
	block: &Block,
	target: Handle<Function>,
	enclosing: Option<Handle<Expression>>,
) -> Option<CallSite> {
	for statement in block {
		match statement {
			Statement::Call {
				function, result, ..
			} if *function == target => {
				return Some(CallSite {
					condition: enclosing,
					result: *result,
				});
			}
			Statement::If {
				condition,
				accept,
				reject,
			} => {
				if let Some(found) = innermost_if_around_call(accept, target, Some(*condition)) {
					return Some(found);
				}
				if let Some(found) = innermost_if_around_call(reject, target, Some(*condition)) {
					return Some(found);
				}
			}
			Statement::Block(inner) => {
				if let Some(found) = innermost_if_around_call(inner, target, enclosing) {
					return Some(found);
				}
			}
			Statement::Loop {
				body, continuing, ..
			} => {
				if let Some(found) = innermost_if_around_call(body, target, enclosing) {
					return Some(found);
				}
				if let Some(found) = innermost_if_around_call(continuing, target, enclosing) {
					return Some(found);
				}
			}
			_ => {}
		}
	}

	None
}

#[test]
fn inner_line_is_only_called_when_facing_is_enabled() {
	let (module, _) = compile(MeshShader::Forward);
	let (inner_line, _) = module
		.functions
		.iter()
		.find(|(_, func)| func.name.as_deref() == Some("inner_line"))
		.expect("the mesh shader defines inner_line");
	let (_, shade_mesh) = module
		.functions
		.iter()
		.find(|(_, func)| func.name.as_deref() == Some("shade_mesh"))
		.expect("the mesh shader defines shade_mesh");

	let call = innermost_if_around_call(&shade_mesh.body, inner_line, None)
		.expect("shade_mesh calls inner_line");
	let condition = call
		.condition
		.expect("inner_line call must be guarded by an if");

	assert!(
		matches!(
			shade_mesh.expressions[condition],
			Expression::Binary {
				op: BinaryOperator::Greater,
				..
			}
		),
		"inner_line must sit directly inside `if (globals.ink.y > 0.0)`, not an outer `||` guard"
	);

	if let Some(result) = call.result {
		let discarded_by_select = shade_mesh.expressions.iter().any(|(_, expr)| {
			matches!(
				*expr,
				Expression::Select { accept, reject, .. } if accept == result || reject == result
			)
		});
		assert!(
			!discarded_by_select,
			"inner_line result is fed into eager select(), wasting 3D noise and fwidth when \
			 facing == 0"
		);
	}
}

/// Ensures `fs_mesh_solid` contains zero `discard` statements anywhere in its
/// static call graph so Apple Silicon TBDR hardware HSR and Early-Z stay active.
#[test]
fn solid_mesh_fragment_has_no_discard_in_msl() {
	fn has_discard(module: &naga::Module, block: &Block) -> bool {
		block.iter().any(|stmt| match stmt {
			Statement::Kill => true,
			Statement::Call { function, .. } => {
				has_discard(module, &module.functions[*function].body)
			}
			Statement::Block(inner) => has_discard(module, inner),
			Statement::If { accept, reject, .. } => {
				has_discard(module, accept) || has_discard(module, reject)
			}
			Statement::Switch { cases, .. } => cases.iter().any(|c| has_discard(module, &c.body)),
			Statement::Loop {
				body, continuing, ..
			} => has_discard(module, body) || has_discard(module, continuing),
			_ => false,
		})
	}

	for shader in MeshShader::ALL {
		for surface in SurfaceKind::ALL {
			let (module, _) = compile_for(shader, surface);
			for name in [
				"fs_mesh_solid",
				"fs_mesh_solid_slim",
				"fs_mesh_solid_compact",
				"fs_mesh_solid_compact_normal",
			] {
				let entry = module
					.entry_points
					.iter()
					.find(|e| e.name == name)
					.expect("solid fragment entry point");
				assert!(
					!has_discard(&module, &entry.function.body),
					"{shader:?} ({surface:?}) {name} must not contain discard"
				);
			}
		}
	}
}
