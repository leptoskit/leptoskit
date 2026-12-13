//! Sandboxed custom WGSL [`RuntimeEffect`] validation and wrapper generation.
//!
//! Untrusted or user-supplied fragment snippets are wrapped into a fixed
//! render-pipeline template, parsed and validated with `naga` using WebGL2
//! baseline capabilities (`Capabilities::empty()`), and statically audited to
//! forbid storage buffers, atomics, workgroup memory, unauthorized resource
//! handles, recursion, and deeply nested loops before any shader ever reaches
//! the GPU driver.

use naga::AddressSpace;
use naga::Block;
use naga::Statement;
use naga::TypeInner;
use naga::valid::Capabilities;
use naga::valid::ValidationFlags;
use naga::valid::Validator;

use crate::model::RuntimeEffect;

/// Maximum source length accepted for a custom [`RuntimeEffect`] snippet.
pub const MAX_EFFECT_SOURCE_BYTES: usize = 16_384;
/// Maximum allowed loop nesting depth inside a custom effect.
const MAX_EFFECT_LOOP_DEPTH: usize = 2;
/// Maximum number of registered custom effects kept on one renderer.
pub const MAX_EFFECTS: usize = 128;

/// Why a custom WGSL [`RuntimeEffect`] was rejected by the sandbox.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
pub enum RuntimeEffectError {
	/// Source exceeded [`MAX_EFFECT_SOURCE_BYTES`].
	#[error("runtime effect source exceeds {MAX_EFFECT_SOURCE_BYTES} bytes")]
	TooLarge,
	/// Maximum number of registered effects reached.
	#[error("runtime effect limit of {MAX_EFFECTS} reached")]
	LimitReached,
	/// WGSL syntax error.
	#[error("runtime effect WGSL parse error: {0}")]
	Parse(String),
	/// WGSL failed Naga validation under WebGL2-portable capabilities.
	#[error("runtime effect validation failed: {0}")]
	Validation(String),
	/// Shader attempted to use a feature forbidden by the sandbox.
	#[error("runtime effect uses forbidden feature: {0}")]
	Forbidden(&'static str),
}

const EFFECT_TEMPLATE_PREFIX: &str = r"
struct EffectUniforms {
	viewport_origin: vec4<f32>,
	rect: vec4<f32>,
	radii: vec4<f32>,
	m0: vec4<f32>,
	m1: vec4<f32>,
	uniforms: vec4<f32>,
	extra: vec4<f32>,
	srgb_pad: vec4<f32>,
};

@group(0) @binding(0) var<uniform> lk_eff: EffectUniforms;

struct LkEffectOut {
	@builtin(position) pos: vec4<f32>,
	@location(0) p: vec2<f32>,
};

fn lk_eff_srgb_to_linear(c: vec3<f32>) -> vec3<f32> {
	return select(pow((c + 0.055) / 1.055, vec3<f32>(2.4)), c / 12.92, c <= vec3<f32>(0.04045));
}

fn lk_eff_sd_rounded(p: vec2<f32>, half: vec2<f32>, radii: vec4<f32>) -> f32 {
	var r: f32;
	if (p.x > 0.0) {
		r = select(radii.y, radii.z, p.y > 0.0);
	} else {
		r = select(radii.x, radii.w, p.y > 0.0);
	}
	r = min(r, min(half.x, half.y));
	let q = abs(p) - half + vec2<f32>(r);
	return min(max(q.x, q.y), 0.0) + length(max(q, vec2<f32>(0.0))) - r;
}

@vertex
fn vs_effect(@builtin(vertex_index) vi: u32) -> LkEffectOut {
	let corner = vec2<f32>(f32(vi & 1u), f32(vi >> 1u));
	let lo = lk_eff.rect.xy - vec2<f32>(lk_eff.m1.w);
	let hi = lk_eff.rect.xy + lk_eff.rect.zw + vec2<f32>(lk_eff.m1.w);
	let p = mix(lo, hi, corner);
	let screen = vec2<f32>(
		lk_eff.m0.x * p.x + lk_eff.m0.z * p.y + lk_eff.m1.x,
		lk_eff.m0.y * p.x + lk_eff.m0.w * p.y + lk_eff.m1.y,
	);
	let local = screen - lk_eff.viewport_origin.zw;
	var o: LkEffectOut;
	o.pos = vec4<f32>(
		local.x / lk_eff.viewport_origin.x * 2.0 - 1.0,
		1.0 - local.y / lk_eff.viewport_origin.y * 2.0,
		0.0,
		1.0,
	);
	o.p = p;
	return o;
}
";

const EFFECT_TEMPLATE_SUFFIX: &str = r"
@fragment
fn fs_effect(i: LkEffectOut) -> @location(0) vec4<f32> {
	let half = lk_eff.rect.zw * 0.5;
	let q = i.p - (lk_eff.rect.xy + half);
	let d = lk_eff_sd_rounded(q, half, lk_eff.radii);
	let cov = clamp(0.5 - d * lk_eff.m1.z, 0.0, 1.0);
	if (cov <= 0.0) {
		return vec4<f32>(0.0);
	}
	let local_pos = i.p - lk_eff.rect.xy;
	let raw = effect(local_pos, lk_eff.rect.zw, lk_eff.uniforms, lk_eff.extra);
	let c = clamp(raw, vec4<f32>(0.0), vec4<f32>(1.0));
	let premul = vec4<f32>(c.rgb * c.a, c.a) * cov;
	if (lk_eff.srgb_pad.x < 0.5 || premul.a <= 0.0) {
		return premul;
	}
	return vec4<f32>(
		lk_eff_srgb_to_linear(clamp(premul.rgb / premul.a, vec3<f32>(0.0), vec3<f32>(1.0))) * premul.a,
		premul.a,
	);
}
";

/// Validates `effect` against the security sandbox and returns the complete,
/// ready-to-compile WGSL module source.
pub fn validate_and_wrap_effect(effect: &RuntimeEffect) -> Result<String, RuntimeEffectError> {
	if effect.source.len() > MAX_EFFECT_SOURCE_BYTES {
		return Err(RuntimeEffectError::TooLarge);
	}

	if effect.source.contains("@vertex")
		|| effect.source.contains("@fragment")
		|| effect.source.contains("@compute")
		|| effect.source.contains("@group")
		|| effect.source.contains("@binding")
	{
		return Err(RuntimeEffectError::Forbidden(
			"entry points and explicit @group/@binding declarations are disallowed",
		));
	}

	let full = format!(
		"{EFFECT_TEMPLATE_PREFIX}\n{}\n{EFFECT_TEMPLATE_SUFFIX}",
		effect.source
	);
	let module = naga::front::wgsl::parse_str(&full)
		.map_err(|err| RuntimeEffectError::Parse(err.emit_to_string(&full)))?;
	Validator::new(ValidationFlags::all(), Capabilities::empty())
		.validate(&module)
		.map_err(|err| RuntimeEffectError::Validation(err.emit_to_string(&full)))?;

	audit_module(&module)?;
	Ok(full)
}

fn audit_module(module: &naga::Module) -> Result<(), RuntimeEffectError> {
	// Only the template's single uniform buffer `lk_eff` may exist as a global.
	let mut globals_seen = 0_usize;

	for (_, global) in module.global_variables.iter() {
		match global.space {
			AddressSpace::Uniform if global.name.as_deref() == Some("lk_eff") => {
				globals_seen += 1;
			}

			AddressSpace::Storage { .. } => {
				return Err(RuntimeEffectError::Forbidden("storage buffers"));
			}
			AddressSpace::WorkGroup => {
				return Err(RuntimeEffectError::Forbidden("workgroup shared memory"));
			}
			AddressSpace::Handle => {
				return Err(RuntimeEffectError::Forbidden(
					"unauthorized texture or sampler bindings",
				));
			}
			AddressSpace::Immediate => {
				return Err(RuntimeEffectError::Forbidden("push constants / immediates"));
			}
			AddressSpace::Private => {
				return Err(RuntimeEffectError::Forbidden("mutable private globals"));
			}
			_ => {
				return Err(RuntimeEffectError::Forbidden("extra global variables"));
			}
		}
	}

	if globals_seen != 1 {
		return Err(RuntimeEffectError::Forbidden(
			"template uniform binding missing",
		));
	}

	for (_, ty) in module.types.iter() {
		if matches!(ty.inner, TypeInner::Atomic(_)) {
			return Err(RuntimeEffectError::Forbidden("atomic operations"));
		}
	}

	if module.entry_points.len() != 2 {
		return Err(RuntimeEffectError::Forbidden("extra shader entry points"));
	}

	let has_effect_fn = module
		.functions
		.iter()
		.any(|(_, func)| func.name.as_deref() == Some("effect"));

	if !has_effect_fn {
		return Err(RuntimeEffectError::Validation(
			"missing required `fn effect(pos: vec2<f32>, size: vec2<f32>, uniforms: vec4<f32>, extra: vec4<f32>) -> vec4<f32>`".into(),
		));
	}

	for (_, func) in module.functions.iter() {
		audit_block(&func.body, 0)?;
	}

	for ep in &module.entry_points {
		audit_block(&ep.function.body, 0)?;
	}

	Ok(())
}

fn block_has_exit(block: &Block) -> bool {
	block.iter().any(|stmt| match stmt {
		Statement::Break | Statement::Return { .. } | Statement::Kill => true,
		Statement::Block(inner) => block_has_exit(inner),
		Statement::If { accept, reject, .. } => block_has_exit(accept) || block_has_exit(reject),
		Statement::Switch { cases, .. } => cases.iter().any(|c| block_has_exit(&c.body)),
		_ => false,
	})
}

fn audit_block(block: &Block, loop_depth: usize) -> Result<(), RuntimeEffectError> {
	for stmt in block {
		match stmt {
			Statement::Atomic { .. } => {
				return Err(RuntimeEffectError::Forbidden("atomic statements"));
			}
			Statement::ControlBarrier(_) | Statement::MemoryBarrier(_) => {
				return Err(RuntimeEffectError::Forbidden("workgroup barriers"));
			}
			Statement::ImageStore { .. } => {
				return Err(RuntimeEffectError::Forbidden("storage texture writes"));
			}
			Statement::Block(inner) => audit_block(inner, loop_depth)?,
			Statement::If { accept, reject, .. } => {
				audit_block(accept, loop_depth)?;
				audit_block(reject, loop_depth)?;
			}
			Statement::Switch { cases, .. } => {
				for case in cases {
					audit_block(&case.body, loop_depth)?;
				}
			}
			Statement::Loop {
				body,
				continuing,
				break_if,
			} => {
				if loop_depth >= MAX_EFFECT_LOOP_DEPTH {
					return Err(RuntimeEffectError::Forbidden(
						"loops nested deeper than 2 levels",
					));
				}
				if break_if.is_none() && !block_has_exit(body) {
					return Err(RuntimeEffectError::Forbidden(
						"unbounded loop without break or return",
					));
				}

				audit_block(body, loop_depth + 1)?;
				audit_block(continuing, loop_depth + 1)?;
			}
			_ => {}
		}
	}

	Ok(())
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn accepts_valid_pure_fragment_effect() {
		let effect = RuntimeEffect::new(
			r"
			fn effect(pos: vec2<f32>, size: vec2<f32>, uniforms: vec4<f32>, extra: vec4<f32>) -> vec4<f32> {
				let uv = pos / max(size, vec2<f32>(1.0));
				return vec4<f32>(uv.x, uv.y, uniforms.x, 1.0);
			}
			",
		);
		let wrapped = validate_and_wrap_effect(&effect).expect("valid effect");
		assert!(wrapped.contains("fn fs_effect"));
	}

	#[test]
	fn rejects_storage_buffers_extra_entry_points_and_infinite_loops() {
		let storage = RuntimeEffect::new(
			r"
			@group(1) @binding(0) var<storage, read_write> evil: array<u32>;
			fn effect(pos: vec2<f32>, size: vec2<f32>, u: vec4<f32>, e: vec4<f32>) -> vec4<f32> {
				return vec4<f32>(1.0);
			}
			",
		);
		assert!(matches!(
			validate_and_wrap_effect(&storage),
			Err(RuntimeEffectError::Forbidden(_))
		));

		let infinite = RuntimeEffect::new(
			r"
			fn effect(pos: vec2<f32>, size: vec2<f32>, u: vec4<f32>, e: vec4<f32>) -> vec4<f32> {
				loop {}
				return vec4<f32>(1.0);
			}
			",
		);
		assert!(validate_and_wrap_effect(&infinite).is_err());

		let oversized = RuntimeEffect::new("a".repeat(MAX_EFFECT_SOURCE_BYTES + 1));
		assert!(matches!(
			validate_and_wrap_effect(&oversized),
			Err(RuntimeEffectError::TooLarge)
		));
	}
}
