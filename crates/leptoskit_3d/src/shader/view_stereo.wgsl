// Both eyes in one pass: their globals, and entry points that pick the eye's
// before running the same code as `view_mono.wgsl`. Needs MULTIVIEW.

struct StereoView {
	// Views start on multiples of 256 bytes, as dynamic offsets must, so the
	// padding follows from the struct's size: `GLOBALS_STRIDE` in renderer.rs.
	@align(256) globals: Globals,
}

@group(0) @binding(0) var<uniform> views: array<StereoView, 2>;

// The view being drawn. Every entry point sets it first.
var<private> globals: Globals;

fn use_view(view: u32) {
	globals = views[view].globals;
}

@vertex
fn vs_static(vertex: Vertex, instance: Instance, @builtin(view_index) view: u32) -> Varyings {
	use_view(view);
	return on_ground(static_vertex(vertex, instance), instance.params.x);
}

@vertex
fn vs_skinned(vertex: Vertex, skin: Skin, instance: Instance, @builtin(view_index) view: u32) -> Varyings {
	use_view(view);
	return on_ground(skinned_vertex(vertex, skin, instance), NONE);
}

@vertex
fn vs_static_slim(vertex: Vertex, instance: SlimInstance, @builtin(view_index) view: u32) -> SlimVaryings {
	use_view(view);
	return static_vertex_slim(vertex, instance);
}

@vertex
fn vs_skinned_slim(vertex: Vertex, skin: Skin, instance: SlimInstance, @builtin(view_index) view: u32) -> SlimVaryings {
	use_view(view);
	return skinned_vertex_slim(vertex, skin, instance);
}

@vertex
fn vs_static_compact(vertex: CompactVertex, instance: CompactInstance, @builtin(view_index) view: u32) -> CompactVaryings {
	use_view(view);
	return static_vertex_compact(vertex, instance);
}

@vertex
fn vs_skinned_compact(vertex: CompactVertex, skin: Skin, instance: CompactInstance, @builtin(view_index) view: u32) -> CompactVaryings {
	use_view(view);
	return skinned_vertex_compact(vertex, skin, instance);
}

@vertex
fn vs_static_compact_normal(
	vertex: CompactNormalVertex,
	instance: CompactInstance,
	@builtin(view_index) view: u32,
) -> CompactNormalVaryings {
	use_view(view);
	return static_vertex_compact_normal(vertex, instance);
}

@vertex
fn vs_skinned_compact_normal(
	vertex: CompactNormalVertex,
	skin: Skin,
	instance: CompactInstance,
	@builtin(view_index) view: u32,
) -> CompactNormalVaryings {
	use_view(view);
	return skinned_vertex_compact_normal(vertex, skin, instance);
}

@fragment
fn fs_mesh(in: Varyings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return mesh_fragment(in, front);
}

@fragment
fn fs_mesh_solid(in: Varyings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return mesh_fragment_solid(in, front);
}

@fragment
fn fs_mesh_covered(in: Varyings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> Covered {
	use_view(view);
	return covered_samples(mesh_fragment(in, front));
}

@fragment
fn fs_mesh_slim(in: SlimVaryings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return mesh_fragment(unpack_slim(in), front);
}

@fragment
fn fs_mesh_solid_slim(in: SlimVaryings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return mesh_fragment_solid(unpack_slim(in), front);
}

@fragment
fn fs_mesh_covered_slim(in: SlimVaryings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> Covered {
	use_view(view);
	return covered_samples(mesh_fragment(unpack_slim(in), front));
}

@fragment
fn fs_mesh_compact(in: CompactVaryings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return mesh_fragment(unpack_compact(in), front);
}

@fragment
fn fs_mesh_solid_compact(in: CompactVaryings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return mesh_fragment_solid(unpack_compact(in), front);
}

@fragment
fn fs_mesh_covered_compact(in: CompactVaryings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> Covered {
	use_view(view);
	return covered_samples(mesh_fragment(unpack_compact(in), front));
}

@fragment
fn fs_mesh_compact_normal(in: CompactNormalVaryings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return mesh_fragment(unpack_compact_normal(in), front);
}

@fragment
fn fs_mesh_solid_compact_normal(in: CompactNormalVaryings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return mesh_fragment_solid(unpack_compact_normal(in), front);
}

@fragment
fn fs_mesh_covered_compact_normal(in: CompactNormalVaryings, @builtin(front_facing) front: bool, @builtin(view_index) view: u32) -> Covered {
	use_view(view);
	return covered_samples(mesh_fragment(unpack_compact_normal(in), front));
}

@vertex
fn vs_outline_static(
	vertex: OutlineVertex,
	instance: OutlineInstance,
	@location(15) ink_vertex: vec4<f32>,
	@builtin(view_index) view: u32,
) -> OutlineVaryings {
	use_view(view);
	return outline_static_vertex(vertex, instance, ink_vertex);
}

@vertex
fn vs_outline_skinned(
	vertex: OutlineVertex,
	skin: Skin,
	instance: OutlineInstance,
	@location(15) ink_vertex: vec4<f32>,
	@builtin(view_index) view: u32,
) -> OutlineVaryings {
	use_view(view);
	return outline_skinned_vertex(vertex, skin, instance, ink_vertex);
}

@fragment
fn fs_outline(in: OutlineVaryings, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return outline_fragment(in);
}

@fragment
fn fs_outline_solid(in: OutlineVaryings, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return outline_solid_fragment(in);
}

@vertex
fn vs_knockout_static(
	vertex: KnockoutVertex,
	instance: KnockoutInstance,
	@location(15) ink_vertex: vec4<f32>,
	@builtin(view_index) view: u32,
) -> KnockoutVaryings {
	use_view(view);
	return knockout_static_vertex(vertex, instance, ink_vertex);
}

@vertex
fn vs_knockout_skinned(
	vertex: KnockoutVertex,
	skin: Skin,
	instance: KnockoutInstance,
	@location(15) ink_vertex: vec4<f32>,
	@builtin(view_index) view: u32,
) -> KnockoutVaryings {
	use_view(view);
	return knockout_skinned_vertex(vertex, skin, instance, ink_vertex);
}

@fragment
fn fs_knockout(in: KnockoutVaryings, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return knockout_fragment(in);
}

@fragment
fn fs_knockout_solid(in: KnockoutVaryings, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return knockout_solid_fragment(in);
}

@vertex
fn vs_sky(@builtin(vertex_index) index: u32, @builtin(view_index) view: u32) -> SkyVaryings {
	use_view(view);
	return sky_vertex(index);
}

@fragment
fn fs_sky(in: SkyVaryings, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return sky_fragment(in);
}

@vertex
fn vs_shadow(
	@builtin(vertex_index) index: u32,
	instance: ShadowInstance,
	@builtin(view_index) view: u32,
) -> ShadowVaryings {
	use_view(view);
	return ground_shadow_vertex(index, instance);
}

@fragment
fn fs_shadow(in: ShadowVaryings, @builtin(view_index) view: u32) -> @location(0) vec4<f32> {
	use_view(view);
	return ground_shadow_fragment(in);
}
