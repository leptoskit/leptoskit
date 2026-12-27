//! Validates all `leptoskit_canvas` WGSL shaders and sandboxed `RuntimeEffect`
//! wrappers, translating every entry point for each GPU backend the crate
//! draws with: Metal Shading Language, SPIR-V for Vulkan, HLSL for Direct3D 12,
//! and GLSL ES 3.0 for OpenGL ES and WebGL2, within WebGL2's limits on vertex
//! inputs, varyings, and storage bindings.
#![cfg(all(feature = "renderer", not(target_arch = "wasm32")))]

use naga::AddressSpace;
use naga::Binding;
use naga::Handle;
use naga::ShaderStage;
use naga::TypeInner;
use naga::back::glsl;
use naga::back::hlsl;
use naga::back::msl;
use naga::back::spv;
use naga::valid::Capabilities;
use naga::valid::ModuleInfo;
use naga::valid::ValidationFlags;
use naga::valid::Validator;

const SHADERS: &[(&str, &str, usize)] = &[
	("shader.wgsl", include_str!("../src/shader.wgsl"), 6),
	("kawase.wgsl", include_str!("../src/kawase.wgsl"), 1),
	("blend.wgsl", include_str!("../src/blend.wgsl"), 1),
	("backdrop.wgsl", include_str!("../src/backdrop.wgsl"), 1),
];

/// WebGL2's guaranteed `MAX_VERTEX_ATTRIBS`, the lowest of every backend.
const MAX_VERTEX_INPUTS: usize = 16;
/// WebGL2's guaranteed `MAX_VARYING_VECTORS`.
const MAX_VARYINGS: usize = 15;

fn parse(name: &str, source: &str) -> (naga::Module, ModuleInfo) {
	let module = naga::front::wgsl::parse_str(source)
		.unwrap_or_else(|error| panic!("{}", error.emit_to_string_with_path(source, name)));
	// WebGL2 / GLES 3.0 baseline: zero optional Naga capabilities required.
	let info = Validator::new(ValidationFlags::all(), Capabilities::empty())
		.validate(&module)
		.unwrap_or_else(|error| panic!("{}", error.emit_to_string_with_path(source, name)));
	(module, info)
}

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

fn verify_all_backends(name: &str, source: &str, expected_vertex_stages: usize) {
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

	for (_, global) in module.global_variables.iter() {
		assert!(
			!matches!(global.space, AddressSpace::Storage { .. }),
			"{name} global {:?} uses storage buffers, breaking WebGL2/GLES 3.0 portability",
			global.name
		);
	}

	let mut vertex_stages = 0;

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
	assert_eq!(
		vertex_stages, expected_vertex_stages,
		"{name} expected {expected_vertex_stages} vertex stages"
	);
}

#[test]
fn all_canvas_shaders_translate_for_msl_spv_hlsl_and_webgl2() {
	for &(name, source, vertex_stages) in SHADERS {
		verify_all_backends(name, source, vertex_stages);
	}
}

#[test]
fn wrapped_runtime_effect_translates_for_all_backends() {
	let effect = leptoskit_canvas::RuntimeEffect::new(
		r"
		fn effect(pos: vec2<f32>, size: vec2<f32>, uniforms: vec4<f32>, extra: vec4<f32>) -> vec4<f32> {
			let uv = pos / max(size, vec2<f32>(1.0));
			return vec4<f32>(uv.x * uniforms.x, uv.y * uniforms.y, extra.z, 1.0);
		}
		",
	);
	let wrapped = leptoskit_canvas::validate_and_wrap_effect(&effect).expect("valid effect");
	verify_all_backends("runtime_effect.wgsl", &wrapped, 1);
}

#[test]
fn compute_vector_shader_translates_for_msl_spv_and_hlsl() {
	let source = include_str!("../src/compute.wgsl");
	let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|error| {
		panic!("{}", error.emit_to_string_with_path(source, "compute.wgsl"))
	});
	let info = Validator::new(ValidationFlags::all(), Capabilities::default())
		.validate(&module)
		.unwrap_or_else(|error| {
			panic!("{}", error.emit_to_string_with_path(source, "compute.wgsl"))
		});

	let compute_entries = module
		.entry_points
		.iter()
		.filter(|entry| entry.stage == ShaderStage::Compute)
		.count();
	assert_eq!(
		compute_entries, 2,
		"expected cs_bin_tiles + cs_raster_tiles"
	);

	msl::write_string(
		&module,
		&info,
		&msl::Options::default(),
		&msl::PipelineOptions::default(),
	)
	.unwrap_or_else(|error| panic!("compute.wgsl as MSL: {error}"));

	spv::write_vec(&module, &info, &spv::Options::default(), None)
		.unwrap_or_else(|error| panic!("compute.wgsl as SPIR-V: {error}"));

	let mut hlsl_source = String::new();
	hlsl::Writer::new(
		&mut hlsl_source,
		&hlsl::Options::default(),
		&hlsl::PipelineOptions::default(),
	)
	.write(&module, &info, None)
	.unwrap_or_else(|error| panic!("compute.wgsl as HLSL: {error}"));
}
