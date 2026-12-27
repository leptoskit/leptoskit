//! Validates the shaders and translates every entry point for each backend
//! the crate draws with: Metal Shading Language, SPIR-V for Vulkan, HLSL for
//! Direct3D 12, and GLSL ES 3.0 for OpenGL ES and WebGL2, within WebGL2's
//! limits on vertex inputs and varyings. The render tests compile the
//! shaders only for this machine's GPU; this compiles them for all of them,
//! with no GPU.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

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
use naga::back::glsl;
use naga::back::hlsl;
use naga::back::msl;
use naga::back::spv;
use naga::valid::Capabilities;
use naga::valid::ModuleInfo;
use naga::valid::ValidationFlags;
use naga::valid::Validator;

const SHADERS: [(&str, &str); 2] = [
	("shader.wgsl", include_str!("../src/shader.wgsl")),
	("background.wgsl", include_str!("../src/background.wgsl")),
];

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
	for (name, source) in SHADERS {
		let (module, info) = parse(name, source);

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
}

#[test]
fn multiview_shader_translates_for_msl_spv_and_hlsl() {
	let source = leptoskit_3d::multiview_shader_source();
	let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|error| {
		panic!(
			"{}",
			error.emit_to_string_with_path(&source, "shader_multiview.wgsl")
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
			error.emit_to_string_with_path(&source, "shader_multiview.wgsl")
		)
	});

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
	let forward_plus = leptoskit_3d::forward_plus_shader_source();
	let mut registry = leptoskit_3d::ShaderRegistry::new();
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
	let shaders: [(&str, &str); 11] = [
		("post.wgsl", leptoskit_3d::post_shader_source()),
		("clustered.wgsl", leptoskit_3d::clustered_shader_source()),
		("shadow_csm.wgsl", leptoskit_3d::csm_shader_source()),
		("ibl.wgsl", leptoskit_3d::ibl_shader_source()),
		(
			"compute_skin.wgsl",
			leptoskit_3d::compute_skin_shader_source(),
		),
		("cull_hiz.wgsl", leptoskit_3d::cull_hiz_shader_source()),
		("visbuffer.wgsl", leptoskit_3d::visbuffer_shader_source()),
		("taa_ss.wgsl", leptoskit_3d::taa_ss_shader_source()),
		("particles.wgsl", leptoskit_3d::particles_shader_source()),
		("shader_forward_plus.wgsl", &forward_plus),
		("custom_registry.wgsl", &custom_pbr.wgsl),
	];

	for (name, source) in shaders {
		let module = naga::front::wgsl::parse_str(source)
			.unwrap_or_else(|error| panic!("{}", error.emit_to_string_with_path(source, name)));
		let info = Validator::new(
			ValidationFlags::all(),
			Capabilities::SHADER_FLOAT16_IN_FLOAT32,
		)
		.validate(&module)
		.unwrap_or_else(|error| panic!("{}", error.emit_to_string_with_path(source, name)));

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
}

#[test]
fn vertex_stages_fit_webgl2() {
	let mut vertex_stages = 0;

	for (name, source) in SHADERS {
		let (module, _) = parse(name, source);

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
	let (module, _) = parse("shader.wgsl", SHADERS[0].1);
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
	let (module, _) = parse("shader.wgsl", SHADERS[0].1);
	let (_, toon_light) = module
		.functions
		.iter()
		.find(|(_, func)| func.name.as_deref() == Some("toon_light"))
		.expect("shader.wgsl defines toon_light");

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
	let (module, _) = parse("shader.wgsl", SHADERS[0].1);
	let (inner_line, _) = module
		.functions
		.iter()
		.find(|(_, func)| func.name.as_deref() == Some("inner_line"))
		.expect("shader.wgsl defines inner_line");
	let fs_mesh = module
		.entry_points
		.iter()
		.find(|entry| entry.name == "fs_mesh")
		.expect("shader.wgsl defines fs_mesh");

	let call = innermost_if_around_call(&fs_mesh.function.body, inner_line, None)
		.expect("fs_mesh calls inner_line");
	let condition = call
		.condition
		.expect("inner_line call must be guarded by an if");

	assert!(
		matches!(
			fs_mesh.function.expressions[condition],
			Expression::Binary {
				op: BinaryOperator::Greater,
				..
			}
		),
		"inner_line must sit directly inside `if (globals.ink.y > 0.0)`, not an outer `||` guard"
	);

	if let Some(result) = call.result {
		let discarded_by_select = fs_mesh.function.expressions.iter().any(|(_, expr)| {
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
