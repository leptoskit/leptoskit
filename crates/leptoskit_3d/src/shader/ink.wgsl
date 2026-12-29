// Ink lines: the outline around a mesh and the inner line on its surface,
// with the noise that makes them wobble.

// Cells of the line's wobble per unit of the model's own space.
const WOBBLE_FREQUENCY: f32 = 10.0;

// A hash of a point, from 0 to 1, without sines (Hoskins).
fn hash(point: vec3<f32>) -> f32 {
	var q = fract(point * 0.1031);
	q += dot(q, q.zyx + 31.32);
	return fract((q.x + q.y) * q.z);
}

// Smooth value noise, from 0 to 1.
fn noise(point: vec3<f32>) -> f32 {
	let i = floor(point);
	let f = fract(point);
	let u = f * f * (3.0 - 2.0 * f);
	let a = mix(hash(i), hash(i + vec3<f32>(1.0, 0.0, 0.0)), u.x);
	let b = mix(hash(i + vec3<f32>(0.0, 1.0, 0.0)), hash(i + vec3<f32>(1.0, 1.0, 0.0)), u.x);
	let c = mix(hash(i + vec3<f32>(0.0, 0.0, 1.0)), hash(i + vec3<f32>(1.0, 0.0, 1.0)), u.x);
	let d = mix(hash(i + vec3<f32>(0.0, 1.0, 1.0)), hash(i + vec3<f32>(1.0, 1.0, 1.0)), u.x);
	return mix(mix(a, b, u.y), mix(c, d, u.y), u.z);
}

// How much the line's width wanders at a point of the model's own space:
// a factor around 1, fixed to the surface, drawn afresh at each boil step.
fn wobble(local: vec3<f32>) -> f32 {
	return 1.0 + globals.ink.w * (noise(local * WOBBLE_FREQUENCY + globals.ink_noise.xyz) * 2.0 - 1.0);
}

// The inner line where a surface turns away from the viewer, from 0 to 1.
// n·v changes fastest there, so holding the line to a number of pixels of
// its gradient keeps it about half the outline's width, and flat faces seen
// edge on, where it hardly changes, stay clear.
fn inner_line(n_dot_v: f32, local: vec3<f32>, weight: f32) -> f32 {
	let gradient = fwidth(n_dot_v);
	let reach = 0.5 * globals.ink.x * weight * wobble(local) * gradient;
	return globals.ink.y * min(weight, 1.0) * (1.0 - smoothstep(reach, reach + max(gradient, 1.0e-5), n_dot_v));
}

// The ink outline: the mesh again with its front faces culled, each vertex
// pushed out along its outline normal (welded at load, so hard edges stay
// closed) by the line's width in pixels, scaled by its depth so the width
// holds on screen. Pushing along the normal rather than across the screen
// also moves the hull behind the surface it outlines, so it never fights it
// for depth.
struct OutlineVertex {
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	@location(1) normal: vec3<f32>,
}

struct OutlineInstance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	@location(11) params: vec4<u32>,
	@location(14) ink: vec4<f32>,
}

struct OutlineVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) @interpolate(flat) color: vec3<f32>,
	@location(1) view_depth: f32,
}

// The outline normal with the morph targets' change of normal added, in
// the space `transform`'s cofactors map to.
fn outline_normal(transform: mat3x3<f32>, welded: vec3<f32>, normal: vec3<f32>, rest: vec3<f32>) -> vec3<f32> {
	let cofactor = cofactor_matrix(transform);
	let turned = cofactor * (welded + normal - rest);
	let length_squared = dot(turned, turned);
	// A quantized mesh's tiny scale makes the cofactors tiny too, so only an
	// exact zero has no direction.
	return select(vec3<f32>(0.0), turned * inverseSqrt(length_squared), length_squared > 0.0);
}

// `ink.w` is the instance's line weight and `vertex_weight` the model's own,
// from 0 to 2. An instance without a line collapses outside the view.
fn outline(world: vec4<f32>, normal: vec3<f32>, local: vec3<f32>, ink: vec4<f32>, vertex_weight: f32, params_z: u32) -> OutlineVaryings {
	var out: OutlineVaryings;
	out.color = ink.rgb;
	if (ink.w <= 0.0) {
		out.clip = vec4<f32>(0.0, 0.0, -2.0, 1.0);
		out.view_depth = 0.0;
		return out;
	}
	var width: f32;
	if (globals.style.x > 1.5) {
		let extra_idx = params_z & 0x00ffffffu;
		let side_span = max(globals.shade.x - globals.style.w, 1.0e-4);
		let side_to = globals.style.w + side_span;
		let side = globals.style.y - globals.style.z * smoothstep(globals.style.w, side_to, dot(normal, globals.light_direction.xyz));
		let base_width = globals.ink.x * max(side, 0.0) * print_wobble(local, extra_idx);
		// Floor only the base width so part/vertex weights taper smoothly to 0.
		if (base_width > 0.0) {
			width = max(base_width, 1.0) * ink.w * vertex_weight;
		} else {
			width = 0.0;
		}
	} else {
		let shade = 0.5 - 0.5 * dot(normal, globals.light_direction.xyz);
		width = globals.ink.x * ink.w * (1.0 + globals.ink.z * shade) * wobble(local);
		// Hold a 1-pixel floor at full weight (>= 1), tapering the floor down to 0
		// as `ink.w` fades below 1 so fading a part's line out vanishes smoothly;
		// the model's own per-vertex weight may also taper it away.
		width = max(width, min(ink.w, 1.0)) * vertex_weight;
	}
	let depth = (globals.view_projection * world).w;
	let pushed = vec4<f32>(world.xyz + normal * (width * max(depth, 0.0) * globals.ink_noise.w), 1.0);
	out.clip = globals.view_projection * pushed;
	out.view_depth = -(globals.view * pushed).z;
	return out;
}

fn outline_static_vertex(vertex: OutlineVertex, instance: OutlineInstance, ink_vertex: vec4<f32>) -> OutlineVaryings {
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let m = mat3x3<f32>(model[0].xyz, model[1].xyz, model[2].xyz);
	let world_normal = outline_normal(m, ink_vertex.xyz, normal, vertex.normal);
	let local = local_position(vertex.position, instance.params.w);
	return outline(model * vec4<f32>(position, 1.0), world_normal, local, instance.ink, ink_vertex.w + 1.0, instance.params.z);
}

fn outline_skinned_vertex(vertex: OutlineVertex, skin: Skin, instance: OutlineInstance, ink_vertex: vec4<f32>) -> OutlineVaryings {
	var position = vertex.position;
	var normal = vertex.normal;
	morph(instance.params.y, vertex.index, &position, &normal);
	let first = instance.params.x;
	let skinning = joint(first, skin.joints.x) * skin.weights.x
		+ joint(first, skin.joints.y) * skin.weights.y
		+ joint(first, skin.joints.z) * skin.weights.z
		+ joint(first, skin.joints.w) * skin.weights.w;
	let m = mat3x3<f32>(skinning[0].xyz, skinning[1].xyz, skinning[2].xyz);
	let world_normal = outline_normal(m, ink_vertex.xyz, normal, vertex.normal);
	let local = local_position(vertex.position, instance.params.w);
	return outline(skinning * vec4<f32>(position, 1.0), world_normal, local, instance.ink, ink_vertex.w + 1.0, instance.params.z);
}

// The line's colour, exactly as the style or the part set it: no exposure
// or tonemapping, like a clear colour.
fn outline_fragment(in: OutlineVaryings) -> vec4<f32> {
	if (occluded(in.clip, in.view_depth)) {
		discard;
	}
	var color = in.color;
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return vec4<f32>(color, 1.0);
}

// Same as `outline_fragment` without `discard`, enabling hardware Early-Z and
// Early-Stencil rejection when real-world occlusion is inactive.
fn outline_solid_fragment(in: OutlineVaryings) -> vec4<f32> {
	var color = in.color;
	if (globals.params.y > 0.5) {
		color = linear_to_srgb(color);
	}
	return vec4<f32>(color, 1.0);
}
