// Where what each pixel shows was in the last frame, for whatever mixes frames.
//
// The unit is a pixel, x to the right and y down: a pixel's motion added to its
// own place is where to look in the last picture. Neither frame's shift counts
// (see `over_time.wgsl`), so nothing moves while the camera and the scene stand
// still.
//
// The last bits tell what moved by itself, so that whatever it uncovers can be
// told from what it was in front of. The one of x is set where it did, and the one
// of y until it rests.
//
// One triangle over the whole view gives every pixel the camera's motion, from
// its depth. Parts that moved by themselves are then drawn over it.

struct Motion {
	// From this frame's clip space to the last one's, neither of them shifted.
	to_last: mat4x4<f32>,
	// From the world to the last frame's clip space.
	last_view_projection: mat4x4<f32>,
	// The plane of the water's surface in this frame's clip space.
	water: vec4<f32>,
	// xy: how far this frame is shifted, in pixels; zw: the view's size.
	shift_size: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
@group(1) @binding(0) var<uniform> motion: Motion;
@group(1) @binding(1) var depths: texture_depth_2d;

// What was behind the camera was in no pixel. This is far outside of any view.
const NOWHERE: f32 = 32768.0;

// The motion of what was at `last` in the last frame's clip space, and is now at
// `position` in the picture.
fn motion_from(last: vec4<f32>, position: vec2<f32>) -> vec2<f32> {
	if (last.w <= 0.0) {
		return vec2<f32>(NOWHERE);
	}
	let size = motion.shift_size.zw;
	let there = (last.xy / last.w * vec2<f32>(0.5, -0.5) + 0.5) * size;
	return there - (position - motion.shift_size.xy);
}

const MOVES: u32 = 0x00010001u;

// `motion` as it is written, with `marks` for its last bits.
fn marked(motion: vec2<f32>, marks: u32) -> vec2<f32> {
	return unpack2x16float((pack2x16float(motion) & ~MOVES) | marks);
}

@vertex
fn vs_camera(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
	let corner = vec2<f32>(f32((index << 1u) & 2u), f32(index & 2u)) * 2.0 - 1.0;
	return vec4<f32>(corner, 0.0, 1.0);
}

@fragment
fn fs_camera(@builtin(position) position: vec4<f32>) -> @location(0) vec2<f32> {
	let depth = textureLoad(depths, vec2<i32>(position.xy), 0);
	let place = (position.xy - motion.shift_size.xy) / motion.shift_size.zw;
	let across = place * vec2<f32>(2.0, -2.0) + vec2<f32>(-1.0, 1.0);
	// The depth of the water's surface here: past everything where there is none.
	let surface = dot(motion.water.xyw, vec3<f32>(across, 1.0));
	let clip = vec4<f32>(across, min(depth, surface), 1.0);
	return marked(motion_from(motion.to_last * clip, position.xy), select(0u, MOVES, surface < depth));
}

// A part that moved, and how it was before.
struct MovedInstance {
	@location(4) model_0: vec4<f32>,
	@location(5) model_1: vec4<f32>,
	@location(6) model_2: vec4<f32>,
	@location(7) model_3: vec4<f32>,
	// The rows of last frame's matrix.
	@location(8) last_0: vec4<f32>,
	@location(9) last_1: vec4<f32>,
	@location(10) last_2: vec4<f32>,
	// x: joints' first texel; y: morph header's texel; zw: the same for the
	// last frame.
	@location(11) params: vec4<u32>,
	@location(14) marks: u32,
}

struct MovedVaryings {
	@builtin(position) clip: vec4<f32>,
	@location(0) last: vec4<f32>,
	@location(1) @interpolate(flat) marks: u32,
}

fn morphed(header: u32, index: u32, position: vec3<f32>) -> vec3<f32> {
	var moved = position;
	var normal = vec3<f32>(0.0);
	morph(header, index, &moved, &normal);
	return moved;
}

fn skinned(first: u32, skin: Skin, position: vec3<f32>) -> vec4<f32> {
	return skin_position(skin_rows(first, skin), position);
}

@vertex
fn vs_moved(
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	instance: MovedInstance,
) -> MovedVaryings {
	let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
	let last = vec4<f32>(morphed(instance.params.w, index, position), 1.0);
	let last_world = vec3<f32>(dot(instance.last_0, last), dot(instance.last_1, last), dot(instance.last_2, last));
	var out: MovedVaryings;
	out.clip = globals.view_projection * (model * vec4<f32>(morphed(instance.params.y, index, position), 1.0));
	out.last = motion.last_view_projection * vec4<f32>(last_world, 1.0);
	out.marks = instance.marks;
	return out;
}

@vertex
fn vs_moved_skinned(
	@builtin(vertex_index) index: u32,
	@location(0) position: vec3<f32>,
	skin: Skin,
	instance: MovedInstance,
) -> MovedVaryings {
	let last = skinned(instance.params.z, skin, morphed(instance.params.w, index, position));
	var out: MovedVaryings;
	out.clip = globals.view_projection * skinned(instance.params.x, skin, morphed(instance.params.y, index, position));
	out.last = motion.last_view_projection * last;
	out.marks = instance.marks;
	return out;
}

@vertex
fn vs_moved_deformed(
	@location(0) position: vec3<f32>,
	@location(1) last_position: vec3<f32>,
	instance: MovedInstance,
) -> MovedVaryings {
	var out: MovedVaryings;
	out.clip = globals.view_projection * vec4<f32>(position, 1.0);
	out.last = motion.last_view_projection * vec4<f32>(last_position, 1.0);
	out.marks = instance.marks;
	return out;
}

// How far a depth may be from the scene's to be the same surface's. The two are
// worked out alike, but by two shaders.
const SAME_DEPTH: f32 = 1.0e-6;

@fragment
fn fs_moved(in: MovedVaryings) -> @location(0) vec2<f32> {
	// Something nearer hides it, or its material cuts it out here.
	if (abs(in.clip.z - textureLoad(depths, vec2<i32>(in.clip.xy), 0)) > SAME_DEPTH) {
		discard;
	}
	return marked(motion_from(in.last, in.clip.xy), in.marks);
}
